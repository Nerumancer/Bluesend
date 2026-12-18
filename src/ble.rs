//! Bluetooth Low Energy link.
//!
//! Both devices do the same two things at once:
//!   1. advertise a small GATT service and wait for a connection, and
//!   2. scan for another Nullwave advertisement.
//!
//! Only one side may open the connection, so the device with the larger id
//! connects and the other one accepts. Once connected, the two directions are
//! symmetric for the user: the connecting side writes the RX characteristic,
//! the advertising side notifies the TX characteristic.
//!
//! The link logic is the same on Linux and macOS. The `webbluetooth` crate
//! uses BlueZ on Linux and Apple's CoreBluetooth on macOS (both scanning and
//! the advertising/GATT server side). Only the error hints differ.

use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::time::timeout;
use webbluetooth::peripheral::{
    Advertising, AttError, Characteristic, Peripheral, PublishedCharacteristic, Request, Requests,
    Service,
};
use webbluetooth::prelude::*;
use webbluetooth::{Availability, Bluetooth};

use crate::identity::{Identity, parse_adv_name, should_connect};
use crate::link::{LinkEvent, Outgoing};
use crate::proto::{
    Assembler, Kind, MAX_MESSAGE_BYTES, MAX_PACKET, MIN_PACKET, Message, RX_UUID, SERVICE_UUID,
    TX_UUID, fragment, hello_payload,
};

const ADV_MIN: Duration = Duration::from_millis(100);
const ADV_MAX: Duration = Duration::from_millis(150);
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const HELLO_TIMEOUT: Duration = Duration::from_secs(12);
const HEARTBEAT: Duration = Duration::from_secs(2);
const PEER_TIMEOUT: Duration = Duration::from_secs(9);
/// Small pause between notifications so slower stacks do not drop them.
const NOTIFY_GAP: Duration = Duration::from_millis(10);

/// Shown when the local Bluetooth stack does not answer at all.
#[cfg(target_os = "linux")]
const RADIO_NO_ANSWER: &str =
    "Bluetooth is not answering (is bluetoothd running and an adapter present?)";
#[cfg(target_os = "macos")]
const RADIO_NO_ANSWER: &str =
    "Bluetooth is not answering (is Bluetooth turned on and allowed for Nullwave?)";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const RADIO_NO_ANSWER: &str =
    "Bluetooth is not answering (is a Bluetooth Low Energy adapter present?)";

/// Start the radio worker on its own thread.
pub fn spawn(
    identity: Identity,
    outgoing: mpsc::UnboundedReceiver<Outgoing>,
    events: mpsc::UnboundedSender<LinkEvent>,
) {
    let _ = std::thread::Builder::new()
        .name("nullwave-radio".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = events.send(LinkEvent::Status(format!("radio thread failed: {e}")));
                    return;
                }
            };
            runtime.block_on(run(identity, outgoing, events));
        });
}

fn send_status(events: &mpsc::UnboundedSender<LinkEvent>, text: impl Into<String>) {
    let _ = events.send(LinkEvent::Status(text.into()));
}

fn send_event(events: &mpsc::UnboundedSender<LinkEvent>, event: LinkEvent) {
    let _ = events.send(event);
}

enum SessionEnd {
    /// The user quit.
    Shutdown,
    /// A connected session ended. Tell the UI and look for a peer again.
    PeerGone(String),
    /// A connection attempt failed before it was usable. Try again.
    Failed(String),
}

enum WaitHello {
    Hello { username: String, max_packet: u16 },
    Shutdown,
    Closed(String),
}

/// Chooses another Nullwave device to connect to.
///
/// In normal mode only the device with the larger id connects; the smaller id
/// stays on its GATT server and accepts. In scan-only mode (this device could
/// not advertise) it connects to any Nullwave peer it hears.
struct PeerChooser {
    my_id: u64,
    scan_only: bool,
}

impl DeviceChooser for PeerChooser {
    fn choose(&self, mut candidates: Candidates) -> BoxFuture<'static, Option<String>> {
        let my_id = self.my_id;
        let scan_only = self.scan_only;
        Box::pin(async move {
            while let Some(candidate) = candidates.next().await {
                let Some(peer_id) = candidate.name.as_deref().and_then(parse_adv_name) else {
                    continue;
                };
                if should_connect(my_id, peer_id, scan_only) {
                    return Some(candidate.id);
                }
            }
            None
        })
    }
}

async fn run(
    identity: Identity,
    mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
    events: mpsc::UnboundedSender<LinkEvent>,
) {
    send_status(&events, "starting Bluetooth...");

    let bluetooth = Bluetooth::new();
    let options = match DeviceFilter::new().service(SERVICE_UUID) {
        Ok(filter) => RequestDeviceOptions::new().filter(filter),
        Err(e) => {
            send_status(&events, format!("bad service filter: {e}"));
            return;
        }
    };

    'radio: loop {
        // Wait until a usable radio is present.
        match timeout(Duration::from_secs(6), bluetooth.availability()).await {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => {
                send_status(
                    &events,
                    format!("Bluetooth unavailable: {}", describe_availability(reason)),
                );
                if sleep_or_shutdown(Duration::from_secs(3), &mut outgoing).await {
                    return;
                }
                continue;
            }
            Err(_) => {
                send_status(&events, RADIO_NO_ANSWER);
                if sleep_or_shutdown(Duration::from_secs(3), &mut outgoing).await {
                    return;
                }
                continue;
            }
        }

        // Try to publish our own GATT service and prepare an advertisement.
        // If either fails (for example BlueZ or CoreBluetooth refuses the
        // peripheral role), do not stop: keep going in scan-only mode and
        // connect to the peer.
        let (peripheral, mut requests) = Peripheral::new();
        let mut tx_char: Option<PublishedCharacteristic> = None;
        let mut advertising: Option<Advertising> = None;
        let mut setup_problem: Option<String> = None;

        let service = (|| -> webbluetooth::Result<Service> {
            Ok(Service::new(SERVICE_UUID)?
                .characteristic(Characteristic::new(RX_UUID)?.write())
                .characteristic(Characteristic::new(TX_UUID)?.notify()))
        })();
        let adv = (|| -> webbluetooth::Result<Advertising> {
            // Apple has no advertising interval; the crate ignores this
            // preference there and advertises while the app is in front.
            Ok(Advertising::new()
                .local_name(identity.adv_name())
                .service(SERVICE_UUID)?
                .interval(ADV_MIN, ADV_MAX)?)
        })();
        match (service, adv) {
            (Ok(service), Ok(adv)) => match peripheral.publish(service).await {
                Ok(published) => match published.characteristic(TX_UUID) {
                    Some(characteristic) => {
                        tx_char = Some(characteristic);
                        advertising = Some(adv);
                    }
                    None => {
                        setup_problem = Some("TX characteristic missing after publish".into());
                    }
                },
                Err(e) => {
                    setup_problem = Some(format!(
                        "GATT server unavailable: {}",
                        radio_hint(&e.to_string())
                    ));
                }
            },
            (Err(e), _) | (_, Err(e)) => {
                setup_problem = Some(format!("GATT setup failed: {e}"));
            }
        }

        // Advertise and scan until a session ends or fails.
        let mut rebuild = false;
        loop {
            let mut scan_only = tx_char.is_none();
            let mut note = setup_problem.clone();
            if let (Some(_), Some(adv)) = (tx_char.as_ref(), advertising.as_ref()) {
                if !peripheral.is_advertising() {
                    match peripheral.start_advertising(adv.clone()).await {
                        Ok(()) => {}
                        Err(e) => {
                            scan_only = true;
                            note = Some(format!(
                                "advertising unavailable: {}",
                                radio_hint(&e.to_string())
                            ));
                        }
                    }
                }
                if peripheral.is_advertising() {
                    scan_only = false;
                    note = None;
                }
            }
            match note {
                Some(problem) => {
                    send_status(&events, format!("{problem} — scanning to connect instead"));
                }
                None => send_status(&events, "looking for another Nullwave device..."),
            }

            let chooser = PeerChooser {
                my_id: identity.id,
                scan_only,
            };
            let scan = bluetooth.request_device_with(options.clone(), &chooser);
            tokio::pin!(scan);
            let mut assembler = Assembler::new();

            loop {
                tokio::select! {
                    cmd = outgoing.recv() => {
                        match cmd {
                            None | Some(Outgoing::Shutdown) => return,
                            // Not connected yet: drop messages the UI raced to send.
                            Some(_) => {}
                        }
                    }
                    request = requests.next() => {
                        match request {
                            Some(Request::Subscribed { characteristic, .. })
                                if characteristic.as_str() == TX_UUID =>
                            {
                                let Some(tx) = tx_char.as_ref() else {
                                    continue;
                                };
                                peripheral.stop_advertising();
                                assembler.reset();
                                match server_session(
                                    tx,
                                    &mut requests,
                                    &mut outgoing,
                                    &events,
                                    &identity,
                                    &mut assembler,
                                )
                                .await
                                {
                                    SessionEnd::Shutdown => return,
                                    SessionEnd::PeerGone(reason) => {
                                        send_event(&events, LinkEvent::Disconnected { reason });
                                        break;
                                    }
                                    SessionEnd::Failed(reason) => {
                                        send_status(&events, format!("link failed: {reason}"));
                                        break;
                                    }
                                }
                            }
                            Some(Request::Read(read)) => {
                                let _ = read.reject(AttError::ReadNotPermitted);
                            }
                            Some(Request::Write(write)) => {
                                // Writes before the peer subscribed to TX are ignored.
                                write.accept();
                            }
                            Some(_) => {}
                            None => {
                                send_status(&events, "GATT request stream ended — restarting radio");
                                rebuild = true;
                                break;
                            }
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(20)), if scan_only => {
                        send_status(&events, "scan-only for a while — retrying the full radio setup");
                        rebuild = tx_char.is_none();
                        break;
                    }
                    device = &mut scan => {
                        match device {
                            Ok(device) => {
                                peripheral.stop_advertising();
                                assembler.reset();
                                match client_session(
                                    device,
                                    &mut outgoing,
                                    &events,
                                    &identity,
                                    &mut assembler,
                                )
                                .await
                                {
                                    SessionEnd::Shutdown => return,
                                    SessionEnd::PeerGone(reason) => {
                                        send_event(&events, LinkEvent::Disconnected { reason });
                                        break;
                                    }
                                    SessionEnd::Failed(reason) => {
                                        send_status(&events, format!("connect failed: {reason}"));
                                        break;
                                    }
                                }
                            }
                            Err(e) => {
                                send_status(&events, format!("scan retry: {e}"));
                                if sleep_or_shutdown(Duration::from_secs(1), &mut outgoing).await {
                                    return;
                                }
                                break;
                            }
                        }
                    }
                }
            }

            // Drop stale commands so they are never sent to a new peer.
            if drain_outgoing(&mut outgoing) {
                return;
            }
            if sleep_or_shutdown(Duration::from_millis(250), &mut outgoing).await {
                return;
            }
            if rebuild {
                continue 'radio;
            }
        }
    }
}

/// The advertising side, after the other device subscribed to our notifications.
async fn server_session(
    tx_char: &PublishedCharacteristic,
    requests: &mut Requests,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
    events: &mpsc::UnboundedSender<LinkEvent>,
    identity: &Identity,
    assembler: &mut Assembler,
) -> SessionEnd {
    // Wait for the peer to say hello.
    let hello = match timeout(
        HELLO_TIMEOUT,
        wait_for_hello(requests, outgoing, events, assembler),
    )
    .await
    {
        Ok(WaitHello::Hello {
            username,
            max_packet,
        }) => (username, max_packet),
        Ok(WaitHello::Shutdown) => return SessionEnd::Shutdown,
        Ok(WaitHello::Closed(reason)) => return SessionEnd::PeerGone(reason),
        Err(_) => return SessionEnd::Failed("peer did not say hello in time".into()),
    };
    let (peer_name, peer_reported_limit) = hello;
    // The connecting side tells us the ATT payload size. Both directions of a
    // BLE connection share the same MTU, so we use it for notifications too.
    let peer_limit = (peer_reported_limit as usize).clamp(MIN_PACKET, MAX_PACKET);

    let mut msg_id = 0u8;
    let hello = hello_payload(&identity.username, peer_limit as u16);
    if let Err(e) =
        notify_message(tx_char, Kind::Hello, &mut msg_id, &hello, peer_limit, false).await
    {
        return SessionEnd::Failed(format!("sending hello failed: {e}"));
    }
    send_event(events, LinkEvent::Connected { peer: peer_name });

    let mut last_rx = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            cmd = outgoing.recv() => {
                match cmd {
                    None | Some(Outgoing::Shutdown) => return SessionEnd::Shutdown,
                    Some(Outgoing::Text(text)) => {
                        let payload = text.into_bytes();
                        if payload.len() > MAX_MESSAGE_BYTES {
                            send_event(events, LinkEvent::Notice("text is too long to send".into()));
                            continue;
                        }
                        if let Err(e) = notify_message(tx_char, Kind::Text, &mut msg_id, &payload, peer_limit, true).await {
                            return SessionEnd::PeerGone(format!("send failed: {e}"));
                        }
                    }
                    Some(Outgoing::Image(jpeg)) => {
                        if jpeg.len() > MAX_MESSAGE_BYTES {
                            send_event(events, LinkEvent::Notice("image is too large to send".into()));
                            continue;
                        }
                        if let Err(e) = notify_message(tx_char, Kind::Image, &mut msg_id, &jpeg, peer_limit, true).await {
                            return SessionEnd::PeerGone(format!("send failed: {e}"));
                        }
                    }
                }
            }
            request = requests.next() => {
                match request {
                    Some(Request::Write(write)) => {
                        for w in write.writes() {
                            if w.characteristic.as_str() != RX_UUID {
                                continue;
                            }
                            match assembler.push(&w.value) {
                                Ok(Some(Message::Text(text))) => {
                                    send_event(events, LinkEvent::Text { text });
                                }
                                Ok(Some(Message::Image(jpeg))) => {
                                    send_event(events, LinkEvent::Image { jpeg });
                                }
                                Ok(Some(Message::Ping)) | Ok(Some(Message::Hello { .. })) | Ok(None) => {}
                                Err(e) => {
                                    assembler.reset();
                                    send_event(events, LinkEvent::Notice(format!("protocol: {e}")));
                                }
                            }
                        }
                        write.accept();
                        last_rx = Instant::now();
                    }
                    Some(Request::Unsubscribed { .. }) => {
                        return SessionEnd::PeerGone("peer disconnected".into());
                    }
                    Some(Request::Read(read)) => {
                        let _ = read.reject(AttError::ReadNotPermitted);
                    }
                    Some(_) => {}
                    None => return SessionEnd::PeerGone("link closed".into()),
                }
            }
            _ = tick.tick() => {
                if last_rx.elapsed() > PEER_TIMEOUT {
                    return SessionEnd::PeerGone("peer stopped answering".into());
                }
            }
        }
    }
}

async fn wait_for_hello(
    requests: &mut Requests,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
    events: &mpsc::UnboundedSender<LinkEvent>,
    assembler: &mut Assembler,
) -> WaitHello {
    loop {
        tokio::select! {
            cmd = outgoing.recv() => {
                if matches!(cmd, None | Some(Outgoing::Shutdown)) {
                    return WaitHello::Shutdown;
                }
            }
            request = requests.next() => {
                match request {
                    Some(Request::Write(write)) => {
                        let mut found: Option<(String, u16)> = None;
                        for w in write.writes() {
                            if w.characteristic.as_str() != RX_UUID {
                                continue;
                            }
                            match assembler.push(&w.value) {
                                Ok(Some(Message::Hello { username, max_packet })) => {
                                    found = Some((username, max_packet));
                                }
                                Ok(Some(_)) | Ok(None) => {}
                                Err(e) => {
                                    assembler.reset();
                                    send_event(events, LinkEvent::Notice(format!("protocol: {e}")));
                                }
                            }
                        }
                        write.accept();
                        if let Some((username, max_packet)) = found {
                            return WaitHello::Hello { username, max_packet };
                        }
                    }
                    Some(Request::Unsubscribed { .. }) => {
                        return WaitHello::Closed("peer disconnected".into());
                    }
                    Some(Request::Read(read)) => {
                        let _ = read.reject(AttError::ReadNotPermitted);
                    }
                    Some(_) => {}
                    None => return WaitHello::Closed("link closed".into()),
                }
            }
        }
    }
}

/// The device that opened the connection.
async fn client_session(
    device: BluetoothDevice,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
    events: &mpsc::UnboundedSender<LinkEvent>,
    identity: &Identity,
    assembler: &mut Assembler,
) -> SessionEnd {
    let gatt = device.gatt();
    match timeout(IO_TIMEOUT, gatt.connect()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return SessionEnd::Failed(format!("connect: {e}")),
        Err(_) => return SessionEnd::Failed("connect timed out".into()),
    }

    let setup = async {
        let service = gatt.get_primary_service(SERVICE_UUID).await?;
        let rx = service.get_characteristic(RX_UUID).await?;
        let tx = service.get_characteristic(TX_UUID).await?;
        let write_max = rx.max_write_length(true)?;
        let notifications = tx.start_notifications().await?;
        Ok::<_, webbluetooth::Error>((rx, write_max, notifications))
    };
    let (rx, write_max, notifications) = match timeout(IO_TIMEOUT, setup).await {
        Ok(Ok(parts)) => parts,
        Ok(Err(e)) => {
            gatt.disconnect();
            return SessionEnd::Failed(format!("service setup: {e}"));
        }
        Err(_) => {
            gatt.disconnect();
            return SessionEnd::Failed("service setup timed out".into());
        }
    };

    let limit = write_max.clamp(MIN_PACKET, MAX_PACKET);
    tokio::pin!(notifications);
    let disconnects = device.watch_disconnect();
    tokio::pin!(disconnects);
    let mut next_id = 0u8;

    // Say hello, including the ATT payload size we can write.
    let hello = hello_payload(&identity.username, limit as u16);
    if let Err(e) = write_message(&rx, Kind::Hello, &mut next_id, &hello, limit).await {
        gatt.disconnect();
        return SessionEnd::Failed(format!("sending hello failed: {e}"));
    }

    // Wait for the peer's hello before calling the session connected.
    let wake = async {
        loop {
            tokio::select! {
                cmd = outgoing.recv() => {
                    if matches!(cmd, None | Some(Outgoing::Shutdown)) {
                        return WaitHello::Shutdown;
                    }
                }
                value = notifications.next() => {
                    match value {
                        Some(value) => match assembler.push(&value) {
                            Ok(Some(Message::Hello { username, max_packet })) => {
                                return WaitHello::Hello { username, max_packet };
                            }
                            Ok(Some(_)) | Ok(None) => {}
                            Err(e) => {
                                assembler.reset();
                                send_event(events, LinkEvent::Notice(format!("protocol: {e}")));
                            }
                        },
                        None => return WaitHello::Closed("peer disconnected".into()),
                    }
                }
                _ = disconnects.next() => return WaitHello::Closed("peer disconnected".into()),
            }
        }
    };
    let peer_name = match timeout(HELLO_TIMEOUT, wake).await {
        Ok(WaitHello::Hello { username, .. }) => username,
        Ok(WaitHello::Shutdown) => {
            gatt.disconnect();
            return SessionEnd::Shutdown;
        }
        Ok(WaitHello::Closed(reason)) => {
            gatt.disconnect();
            return SessionEnd::Failed(reason);
        }
        Err(_) => {
            gatt.disconnect();
            return SessionEnd::Failed("peer did not say hello in time".into());
        }
    };
    send_event(events, LinkEvent::Connected { peer: peer_name });

    let mut last_tx = Instant::now();
    let mut tick = tokio::time::interval(HEARTBEAT);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            cmd = outgoing.recv() => {
                match cmd {
                    None | Some(Outgoing::Shutdown) => {
                        gatt.disconnect();
                        return SessionEnd::Shutdown;
                    }
                    Some(Outgoing::Text(text)) => {
                        let payload = text.into_bytes();
                        if payload.len() > MAX_MESSAGE_BYTES {
                            send_event(events, LinkEvent::Notice("text is too long to send".into()));
                            continue;
                        }
                        if let Err(e) = write_message(&rx, Kind::Text, &mut next_id, &payload, limit).await {
                            gatt.disconnect();
                            return SessionEnd::PeerGone(format!("send failed: {e}"));
                        }
                        last_tx = Instant::now();
                    }
                    Some(Outgoing::Image(jpeg)) => {
                        if jpeg.len() > MAX_MESSAGE_BYTES {
                            send_event(events, LinkEvent::Notice("image is too large to send".into()));
                            continue;
                        }
                        if let Err(e) = write_message(&rx, Kind::Image, &mut next_id, &jpeg, limit).await {
                            gatt.disconnect();
                            return SessionEnd::PeerGone(format!("send failed: {e}"));
                        }
                        last_tx = Instant::now();
                    }
                }
            }
            value = notifications.next() => {
                match value {
                    Some(value) => match assembler.push(&value) {
                        Ok(Some(Message::Text(text))) => {
                            send_event(events, LinkEvent::Text { text });
                        }
                        Ok(Some(Message::Image(jpeg))) => {
                            send_event(events, LinkEvent::Image { jpeg });
                        }
                        Ok(Some(Message::Hello { .. })) | Ok(Some(Message::Ping)) | Ok(None) => {}
                        Err(e) => {
                            assembler.reset();
                            send_event(events, LinkEvent::Notice(format!("protocol: {e}")));
                        }
                    },
                    None => {
                        gatt.disconnect();
                        return SessionEnd::PeerGone("peer disconnected".into());
                    }
                }
            }
            _ = disconnects.next() => {
                gatt.disconnect();
                return SessionEnd::PeerGone("peer disconnected".into());
            }
            _ = tick.tick() => {
                if last_tx.elapsed() >= HEARTBEAT {
                    // A tiny keepalive lets the other side notice a dead link.
                    if let Err(e) = write_message(&rx, Kind::Ping, &mut next_id, &[], limit).await {
                        gatt.disconnect();
                        return SessionEnd::PeerGone(format!("heartbeat failed: {e}"));
                    }
                    last_tx = Instant::now();
                }
            }
        }
    }
}

async fn write_message(
    rx: &RemoteGattCharacteristic,
    kind: Kind,
    msg_id: &mut u8,
    payload: &[u8],
    max_packet: usize,
) -> webbluetooth::Result<()> {
    let packets = fragment(kind, *msg_id, payload, max_packet);
    *msg_id = msg_id.wrapping_add(1);
    for packet in packets {
        rx.write_value_with_response(&packet).await?;
    }
    Ok(())
}

async fn notify_message(
    tx: &PublishedCharacteristic,
    kind: Kind,
    msg_id: &mut u8,
    payload: &[u8],
    max_packet: usize,
    pace: bool,
) -> Result<(), String> {
    let packets = fragment(kind, *msg_id, payload, max_packet);
    *msg_id = msg_id.wrapping_add(1);
    let count = packets.len();
    for (index, packet) in packets.into_iter().enumerate() {
        tx.notify(&packet).await.map_err(|e| e.to_string())?;
        if pace && index + 1 < count {
            tokio::time::sleep(NOTIFY_GAP).await;
        }
    }
    Ok(())
}

/// Sleep, but wake up at once when the user quits. Returns `true` on shutdown.
async fn sleep_or_shutdown(
    duration: Duration,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
) -> bool {
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return false,
            cmd = outgoing.recv() => {
                if matches!(cmd, None | Some(Outgoing::Shutdown)) {
                    return true;
                }
            }
        }
    }
}

fn drain_outgoing(outgoing: &mut mpsc::UnboundedReceiver<Outgoing>) -> bool {
    let mut shutdown = false;
    while let Ok(cmd) = outgoing.try_recv() {
        if matches!(cmd, Outgoing::Shutdown) {
            shutdown = true;
        }
    }
    shutdown
}

fn describe_availability(reason: Availability) -> &'static str {
    match reason {
        Availability::PoweredOff => "Bluetooth is turned off",
        Availability::Unauthorized => "Bluetooth permission was denied",
        Availability::Unsupported => "this machine has no Bluetooth Low Energy adapter",
        Availability::Resetting => "the adapter is resetting",
        Availability::Unknown => "the adapter state is unknown",
    }
}

/// Linux: add a short, distro-friendly hint to common BlueZ error messages.
#[cfg(target_os = "linux")]
fn radio_hint(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("accessdenied")
        || lower.contains("notauthorized")
        || lower.contains("not authorized")
        || lower.contains("notpermitted")
        || lower.contains("not permitted")
    {
        return format!(
            "{message} (BlueZ refused it; check that bluetoothd is running and `nullwave --check` passes)"
        );
    }
    if lower.contains("advertis") || lower.contains("invalid parameters") {
        return format!(
            "{message} (advertising was rejected; on Fedora run `nullwave --check` and keep bluez updated)"
        );
    }
    message.to_string()
}

/// macOS: point at the Bluetooth privacy switch when CoreBluetooth denies
/// access. Apple has no advertising interval and no BlueZ-style setup errors.
#[cfg(target_os = "macos")]
fn radio_hint(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("unauthorized")
        || lower.contains("not authorized")
        || lower.contains("denied")
        || lower.contains("permission")
    {
        return format!(
            "{message} (allow Bluetooth for Nullwave in System Settings → Privacy & Security → Bluetooth)"
        );
    }
    message.to_string()
}

/// Other systems have no platform-specific radio hints.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn radio_hint(message: &str) -> String {
    message.to_string()
}
