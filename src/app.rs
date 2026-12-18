//! Chat state and radio events for the Nullwave desktop app.
//!
//! This module has no widget code, so message flow, link states and error
//! cases can be tested without a display.

use std::path::Path;

use gtk4::glib;
use tokio::sync::mpsc;

use crate::identity::Identity;
use crate::image;
use crate::link::{LinkEvent, Outgoing};

pub const MAX_MESSAGE_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mine,
    Peer,
    System,
    Error,
}

#[derive(Debug, Clone)]
pub enum Body {
    Text(String),
    Image {
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone)]
pub struct ChatItem {
    pub kind: Kind,
    pub from: String,
    pub body: Body,
    pub time: String,
}

impl ChatItem {
    fn text(kind: Kind, from: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            kind,
            from: from.into(),
            body: Body::Text(text.into()),
            time: clock_now(),
        }
    }

    fn image(kind: Kind, from: impl Into<String>, jpeg: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            kind,
            from: from.into(),
            body: Body::Image {
                jpeg,
                width,
                height,
            },
            time: clock_now(),
        }
    }

    /// Text shown in the left label column of a chat row.
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Mine => "YOU".into(),
            Kind::Peer => self.from.to_uppercase(),
            Kind::System => "SYS".into(),
            Kind::Error => "ERROR".into(),
        }
    }

    pub fn kind_class(&self) -> &'static str {
        match self.kind {
            Kind::Mine => "mine",
            Kind::Peer => "peer",
            Kind::System => "sys",
            Kind::Error => "error",
        }
    }

    pub fn image_caption(&self) -> Option<String> {
        match &self.body {
            Body::Image {
                jpeg,
                width,
                height,
            } => Some(format!(
                "[IMAGE {width}×{height} PX · {}]",
                format_kb(jpeg.len())
            )),
            Body::Text(_) => None,
        }
    }

    /// Small line under the message body: the image caption and the time.
    pub fn meta_text(&self) -> String {
        match self.image_caption() {
            Some(caption) => format!("{caption} · {}", self.time),
            None => self.time.clone(),
        }
    }
}

/// Status text that means the radio cannot work at all right now.
fn status_is_radio_error(status: &str) -> bool {
    let lower = status.to_ascii_lowercase();
    [
        "radio thread failed",
        "bad service filter",
        "bluetooth unavailable",
        "bluetooth is not answering",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn format_kb(bytes: usize) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 10.0 {
        format!("{kb:.1} KB")
    } else {
        format!("{kb:.0} KB")
    }
}

/// Local wall clock time as `HH:MM`, for the small line under each message.
fn clock_now() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|time| time.format("%H:%M").ok())
        .map(|text| text.to_string())
        .unwrap_or_else(|| "--:--".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
}

impl Tone {
    pub fn css_class(self) -> &'static str {
        match self {
            Tone::Ok => "ok",
            Tone::Warn => "warn",
            Tone::Bad => "bad",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendResult {
    Sent,
    Empty,
    NotLinked,
    RadioDown,
}

pub struct InfoData {
    pub device: String,
    pub node_id: String,
    pub adv_name: String,
    pub link: String,
    pub radio: String,
    pub messages: String,
    pub images: String,
}

impl InfoData {
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        vec![
            ("DEVICE", self.device.clone()),
            ("NODE ID", self.node_id.clone()),
            ("ADVERTISEMENT", self.adv_name.clone()),
            ("LINK", self.link.clone()),
            ("RADIO", self.radio.clone()),
            ("MESSAGES", self.messages.clone()),
            ("IMAGES", self.images.clone()),
            ("VERSION", format!("v{}", env!("CARGO_PKG_VERSION"))),
        ]
    }
}

/// Text for the Help panel.
pub struct HelpContent {
    pub controls: &'static [(&'static str, &'static str)],
    pub buttons: &'static [(&'static str, &'static str)],
    pub notes: &'static [&'static str],
}

pub fn help_content() -> HelpContent {
    HelpContent {
        controls: &[
            ("Enter", "send the message"),
            ("Esc", "close a panel, or clear the message box"),
            ("Ctrl+Q", "close Nullwave"),
        ],
        buttons: &[
            ("[ IMG ]", "send a PNG or JPEG picture"),
            ("[ CLEAR ]", "clear this chat on this device"),
            ("[ INFO ]", "device and link details"),
            ("[ HELP ]", "this panel"),
        ],
        notes: &[
            "Run it on both devices. They find each other by themselves.",
            "Your name is your device login user. There are no accounts.",
            "Chats stay in memory only and vanish when Nullwave closes.",
            "Drag a PNG or JPEG file onto the window, or click [ IMG ], to send a picture.",
            "Only the small compressed copy is sent.",
        ],
    }
}

pub struct App {
    identity: Identity,
    out_tx: mpsc::UnboundedSender<Outgoing>,
    events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    connected: Option<String>,
    status: String,
    radio_dead: bool,
    items: Vec<ChatItem>,
    chat_epoch: u64,
}

impl App {
    pub fn new(
        identity: Identity,
        out_tx: mpsc::UnboundedSender<Outgoing>,
        events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    ) -> Self {
        Self {
            identity,
            out_tx,
            events_rx,
            connected: None,
            status: "starting Bluetooth...".into(),
            radio_dead: false,
            items: Vec::new(),
            chat_epoch: 0,
        }
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    #[cfg(test)]
    pub fn connected(&self) -> Option<&str> {
        self.connected.as_deref()
    }

    pub fn items(&self) -> &[ChatItem] {
        &self.items
    }

    /// Goes up when the chat is cleared, so the view knows to drop its rows.
    pub fn chat_epoch(&self) -> u64 {
        self.chat_epoch
    }

    fn radio_failed(&self) -> bool {
        status_is_radio_error(&self.status)
    }

    fn scan_only(&self) -> bool {
        let lower = self.status.to_ascii_lowercase();
        lower.contains("scan-only") || lower.contains("scanning to connect instead")
    }

    /// Word shown on the status line, with the colour tone to use.
    pub fn status_word(&self) -> (&'static str, Tone) {
        if self.connected.is_some() {
            ("READY", Tone::Ok)
        } else if self.radio_failed() {
            ("RADIO ERROR", Tone::Bad)
        } else if self.scan_only() {
            ("SCAN ONLY", Tone::Warn)
        } else {
            ("SEARCHING", Tone::Warn)
        }
    }

    /// Link state shown after the radio address in the top bar.
    pub fn link_word(&self) -> (&'static str, Tone) {
        if self.connected.is_some() {
            ("LINKED", Tone::Ok)
        } else if self.radio_failed() {
            ("RADIO ERROR", Tone::Bad)
        } else if self.scan_only() {
            ("SCAN ONLY", Tone::Warn)
        } else {
            ("SCANNING", Tone::Warn)
        }
    }

    /// Name of the current chat, shown on the right side of the status line.
    pub fn chat_name(&self) -> String {
        match &self.connected {
            Some(peer) => peer.to_uppercase(),
            None => "NEW CHAT".into(),
        }
    }

    /// Take every event the radio worker has sent so far. Returns true when
    /// there was at least one event.
    pub fn handle_events(&mut self) -> bool {
        let mut any = false;
        while let Ok(event) = self.events_rx.try_recv() {
            any = true;
            match event {
                LinkEvent::Status(status) => {
                    if status_is_radio_error(&status) && !self.radio_dead {
                        self.radio_dead = true;
                        self.push_error(format!(
                            "radio: {status}. open INFO for details, or run nullwave --check."
                        ));
                    }
                    self.status = status;
                }
                LinkEvent::Connected { peer } => {
                    self.connected = Some(peer.clone());
                    self.status = format!("linked with {peer}");
                    self.push_system(format!("link up with {peer}"));
                }
                LinkEvent::Disconnected { reason } => {
                    self.connected = None;
                    self.status = "looking for another Nullwave device...".into();
                    self.push_system(format!("link closed ({reason}) — searching again"));
                }
                LinkEvent::Text { text } => {
                    let peer = self.connected.clone().unwrap_or_else(|| "peer".to_string());
                    self.push_peer_text(peer, text);
                }
                LinkEvent::Image { jpeg } => {
                    let peer = self.connected.clone().unwrap_or_else(|| "peer".to_string());
                    match image::decode(&jpeg) {
                        Ok(img) => {
                            let (width, height) = (img.width(), img.height());
                            self.push_item(ChatItem::image(Kind::Peer, peer, jpeg, width, height));
                        }
                        Err(_) => {
                            self.push_error("received an image, but it could not be decoded");
                        }
                    }
                }
                LinkEvent::Notice(note) => {
                    self.push_system(note);
                }
            }
        }
        any
    }

    fn push_item(&mut self, item: ChatItem) {
        self.items.push(item);
    }

    fn push_system(&mut self, text: impl Into<String>) {
        self.push_item(ChatItem::text(Kind::System, "", text));
    }

    fn push_error(&mut self, text: impl Into<String>) {
        self.push_item(ChatItem::text(Kind::Error, "", text));
    }

    fn push_mine_text(&mut self, text: String) {
        let from = self.identity.username.clone();
        self.push_item(ChatItem::text(Kind::Mine, from, text));
    }

    fn push_peer_text(&mut self, peer: String, text: String) {
        self.push_item(ChatItem::text(Kind::Peer, peer, text));
    }

    /// Send the text in the message box.
    ///
    /// On `NotLinked` and `RadioDown` the caller keeps the draft in the box and
    /// an `ERROR` row explains why it was not sent.
    pub fn submit(&mut self, text: &str) -> SendResult {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return SendResult::Empty;
        }
        if self.connected.is_none() {
            self.push_error(
                "not linked — message not sent. i'll keep it in the box; send again when the other device is found.",
            );
            return SendResult::NotLinked;
        }
        let message = trimmed.to_string();
        if self.out_tx.send(Outgoing::Text(message.clone())).is_err() {
            self.push_error(
                "the radio worker is not running — message not sent. run nullwave --check and restart nullwave.",
            );
            return SendResult::RadioDown;
        }
        self.push_mine_text(message);
        SendResult::Sent
    }

    /// Check whether the image picker may open. When no peer is linked this
    /// adds an `ERROR` row and returns false.
    pub fn can_pick_image(&mut self) -> bool {
        if self.connected.is_none() {
            self.push_error("not linked — connect the other device before sending an image.");
            return false;
        }
        true
    }

    /// Compress a PNG or JPEG file and send it over the link.
    pub fn send_image_path(&mut self, path: &Path) -> Result<(), String> {
        if self.connected.is_none() {
            let message = "not linked — image not sent. connect the other device first.";
            self.push_error(message);
            return Err(message.into());
        }
        let prepared = match image::prepare(path) {
            Ok(prepared) => prepared,
            Err(error) => {
                let message = format!("image not sent: {error}");
                self.push_error(message.clone());
                return Err(message);
            }
        };
        if self
            .out_tx
            .send(Outgoing::Image(prepared.jpeg.clone()))
            .is_err()
        {
            let message = "the radio worker is not running — image not sent. run nullwave --check and restart nullwave.";
            self.push_error(message);
            return Err(message.into());
        }
        let from = self.identity.username.clone();
        self.push_item(ChatItem::image(
            Kind::Mine,
            from,
            prepared.jpeg,
            prepared.width,
            prepared.height,
        ));
        Ok(())
    }

    /// Add an `ERROR` row, e.g. when a desktop dialog fails.
    pub fn report_error(&mut self, text: impl Into<String>) {
        self.push_error(text);
    }

    /// Clear the chat on this device only.
    pub fn clear_chat(&mut self) {
        self.items.clear();
        self.chat_epoch = self.chat_epoch.wrapping_add(1);
    }

    /// Tell the radio worker to stop when the window closes.
    pub fn shutdown(&mut self) {
        let _ = self.out_tx.send(Outgoing::Shutdown);
    }

    pub fn info(&self) -> InfoData {
        let mut sent_text = 0usize;
        let mut recv_text = 0usize;
        let mut sent_images = 0usize;
        let mut recv_images = 0usize;
        for item in &self.items {
            match (item.kind, &item.body) {
                (Kind::Mine, Body::Text(_)) => sent_text += 1,
                (Kind::Peer, Body::Text(_)) => recv_text += 1,
                (Kind::Mine, Body::Image { .. }) => sent_images += 1,
                (Kind::Peer, Body::Image { .. }) => recv_images += 1,
                _ => {}
            }
        }
        InfoData {
            device: self.identity.username.clone(),
            node_id: format!("{:016x}", self.identity.id),
            adv_name: self.identity.adv_name(),
            link: match &self.connected {
                Some(peer) => format!("LINKED TO {}", peer.to_uppercase()),
                None => format!("{} — NO PEER YET", self.link_word().0),
            },
            radio: self.status.clone(),
            messages: format!("{sent_text} SENT · {recv_text} RECEIVED"),
            images: format!("{sent_images} SENT · {recv_images} RECEIVED"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use tokio::sync::mpsc;

    fn test_app_with_events() -> (
        App,
        mpsc::UnboundedSender<LinkEvent>,
        mpsc::UnboundedReceiver<Outgoing>,
    ) {
        let identity = Identity {
            username: "tester".into(),
            id: 0x1234_5678_9abc_def0,
        };
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        (App::new(identity, out_tx, ev_rx), ev_tx, out_rx)
    }

    fn test_app() -> (App, mpsc::UnboundedReceiver<Outgoing>) {
        let (app, ev_tx, out_rx) = test_app_with_events();
        drop(ev_tx);
        (app, out_rx)
    }

    fn make_test_png(width: u32, height: u32) -> PathBuf {
        let img = ::image::RgbImage::from_fn(width, height, |x, y| {
            ::image::Rgb([(x * 2) as u8, (y * 3) as u8, 120])
        });
        let path = std::env::temp_dir().join(format!(
            "nullwave-app-test-{}-{}-{}.png",
            std::process::id(),
            width,
            height
        ));
        img.save(&path).unwrap();
        path
    }

    fn jpeg_for_test() -> Vec<u8> {
        let img = ::image::DynamicImage::ImageRgb8(::image::RgbImage::from_fn(40, 30, |x, y| {
            ::image::Rgb([(x * 6) as u8, (y * 8) as u8, 120])
        }));
        let mut jpeg = Vec::new();
        let mut encoder = ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60);
        encoder.encode_image(&img).unwrap();
        jpeg
    }

    #[test]
    fn welcome_state_is_searching() {
        let (app, _rx) = test_app();
        assert_eq!(app.status_word(), ("SEARCHING", Tone::Warn));
        assert_eq!(app.link_word(), ("SCANNING", Tone::Warn));
        assert_eq!(app.chat_name(), "NEW CHAT");
        assert!(app.items().is_empty());
        assert_eq!(app.chat_epoch(), 0);
    }

    #[test]
    fn blank_text_is_ignored() {
        let (mut app, _rx) = test_app();
        assert_eq!(app.submit("   \n "), SendResult::Empty);
        assert!(app.items().is_empty());
    }

    #[test]
    fn typing_without_a_peer_keeps_the_draft_as_an_error() {
        let (mut app, mut rx) = test_app();
        assert_eq!(app.submit("hello"), SendResult::NotLinked);
        assert!(rx.try_recv().is_err(), "nothing should reach the radio");
        assert_eq!(app.items().len(), 1);
        assert_eq!(app.items()[0].kind, Kind::Error);
        assert_eq!(app.items()[0].label(), "ERROR");
        match &app.items()[0].body {
            Body::Text(text) => assert!(text.contains("not linked") && text.contains("box")),
            _ => panic!("expected text"),
        }
        assert_eq!(app.status_word().0, "SEARCHING");
    }

    #[test]
    fn linked_send_goes_to_the_radio_and_the_chat() {
        let (mut app, ev_tx, mut rx) = test_app_with_events();
        ev_tx
            .send(LinkEvent::Connected { peer: "bob".into() })
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.status_word(), ("READY", Tone::Ok));
        assert_eq!(app.link_word(), ("LINKED", Tone::Ok));
        assert_eq!(app.chat_name(), "BOB");

        assert_eq!(app.submit("  hi bob  "), SendResult::Sent);
        match rx.try_recv().unwrap() {
            Outgoing::Text(text) => assert_eq!(text, "hi bob"),
            other => panic!("unexpected outgoing: {other:?}"),
        }
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Mine);
        assert_eq!(last.label(), "YOU");
        assert_eq!(last.time.len(), 5);
        assert!(last.time.contains(':'));
        match &last.body {
            Body::Text(text) => assert_eq!(text, "hi bob"),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn send_failure_when_the_radio_worker_is_gone() {
        let (mut app, rx) = test_app();
        drop(rx);
        app.connected = Some("bob".into());
        assert_eq!(app.submit("hello"), SendResult::RadioDown);
        assert!(!app.items().iter().any(|item| item.kind == Kind::Mine));
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Error);
        match &last.body {
            Body::Text(text) => assert!(text.contains("radio worker is not running")),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn link_events_update_chat_status_and_radio_error() {
        let (mut app, ev_tx, _rx) = test_app_with_events();
        ev_tx
            .send(LinkEvent::Connected { peer: "bob".into() })
            .unwrap();
        ev_tx
            .send(LinkEvent::Text {
                text: "hi there".into(),
            })
            .unwrap();
        ev_tx
            .send(LinkEvent::Image {
                jpeg: jpeg_for_test(),
            })
            .unwrap();
        ev_tx
            .send(LinkEvent::Notice("protocol: bad packet".into()))
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.connected(), Some("bob"));
        let labels: Vec<String> = app.items().iter().map(|item| item.label()).collect();
        assert_eq!(labels[0], "SYS");
        assert_eq!(labels[1], "BOB");
        assert_eq!(labels[2], "BOB");
        assert_eq!(labels[3], "SYS");
        match &app.items()[1].body {
            Body::Text(text) => assert_eq!(text, "hi there"),
            _ => panic!("expected text"),
        }
        let caption = app.items()[2].image_caption().unwrap();
        assert!(
            caption.starts_with("[IMAGE 40×30 PX · "),
            "caption: {caption}"
        );
        assert!(app.items()[2].meta_text().contains(" · "));
        match &app.items()[3].body {
            Body::Text(text) => assert_eq!(text, "protocol: bad packet"),
            _ => panic!("expected text"),
        }

        ev_tx
            .send(LinkEvent::Disconnected {
                reason: "timeout".into(),
            })
            .unwrap();
        assert!(app.handle_events());
        assert!(app.connected().is_none());
        assert_eq!(app.status_word(), ("SEARCHING", Tone::Warn));
        let last = app.items().last().unwrap();
        match &last.body {
            Body::Text(text) => assert_eq!(text, "link closed (timeout) — searching again"),
            _ => panic!("expected text"),
        }

        ev_tx
            .send(LinkEvent::Status(
                "advertising unavailable: denied — scanning to connect instead".into(),
            ))
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.status_word(), ("SCAN ONLY", Tone::Warn));
        assert_eq!(app.link_word(), ("SCAN ONLY", Tone::Warn));
        assert!(app.info().link.starts_with("SCAN ONLY"));

        ev_tx
            .send(LinkEvent::Status("radio thread failed: boom".into()))
            .unwrap();
        ev_tx
            .send(LinkEvent::Status("radio thread failed: boom".into()))
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.status_word(), ("RADIO ERROR", Tone::Bad));
        assert_eq!(app.link_word(), ("RADIO ERROR", Tone::Bad));
        let error_rows: Vec<_> = app
            .items()
            .iter()
            .filter(|item| item.kind == Kind::Error)
            .collect();
        assert_eq!(error_rows.len(), 1, "the fatal radio error is shown once");
        match &error_rows[0].body {
            Body::Text(text) => assert!(text.contains("radio: radio thread failed: boom")),
            _ => panic!("expected text"),
        }

        ev_tx
            .send(LinkEvent::Status("bluetooth unavailable: nope".into()))
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.status_word(), ("RADIO ERROR", Tone::Bad));
    }

    #[test]
    fn radio_unavailable_status_explains_itself_once() {
        let (mut app, ev_tx, _rx) = test_app_with_events();
        ev_tx
            .send(LinkEvent::Status("bluetooth unavailable: denied".into()))
            .unwrap();
        ev_tx
            .send(LinkEvent::Status("bluetooth unavailable: denied".into()))
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.status_word(), ("RADIO ERROR", Tone::Bad));
        assert_eq!(app.link_word(), ("RADIO ERROR", Tone::Bad));
        let errors: Vec<_> = app
            .items()
            .iter()
            .filter(|item| item.kind == Kind::Error)
            .collect();
        assert_eq!(errors.len(), 1, "one error row explains the radio problem");
        match &errors[0].body {
            Body::Text(text) => {
                assert!(text.contains("radio: bluetooth unavailable: denied"));
                assert!(text.contains("nullwave --check"));
            }
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn text_without_a_link_and_broken_images_are_handled() {
        let (mut app, ev_tx, _rx) = test_app_with_events();
        ev_tx.send(LinkEvent::Text { text: "boo".into() }).unwrap();
        ev_tx
            .send(LinkEvent::Image {
                jpeg: b"nope".to_vec(),
            })
            .unwrap();
        assert!(app.handle_events());
        assert_eq!(app.items()[0].label(), "PEER");
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Error);
        match &last.body {
            Body::Text(text) => assert!(text.contains("could not be decoded")),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn image_needs_a_peer_before_picking() {
        let (mut app, _rx) = test_app();
        assert!(!app.can_pick_image());
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Error);
        match &last.body {
            Body::Text(text) => assert!(text.contains("not linked")),
            _ => panic!("expected text"),
        }
        app.connected = Some("bob".into());
        assert!(app.can_pick_image());
        assert_eq!(app.items().len(), 1);
    }

    #[test]
    fn image_path_sends_and_adds_a_picture_row() {
        let (mut app, ev_tx, mut rx) = test_app_with_events();
        ev_tx
            .send(LinkEvent::Connected { peer: "bob".into() })
            .unwrap();
        app.handle_events();
        let path = make_test_png(40, 30);
        assert!(app.send_image_path(&path).is_ok());
        let _ = fs::remove_file(&path);
        match rx.try_recv().unwrap() {
            Outgoing::Image(jpeg) => assert!(jpeg.len() > 50),
            other => panic!("unexpected outgoing: {other:?}"),
        }
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Mine);
        let caption = last.image_caption().unwrap();
        assert!(
            caption.starts_with("[IMAGE 40×30 PX · "),
            "caption: {caption}"
        );

        assert!(
            app.send_image_path(Path::new("/definitely/not/here.png"))
                .is_err()
        );
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Error);
        match &last.body {
            Body::Text(text) => assert!(text.contains("image not sent")),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn image_failure_when_the_radio_worker_is_gone() {
        let (mut app, rx) = test_app();
        drop(rx);
        app.connected = Some("bob".into());
        let path = make_test_png(24, 16);
        assert!(app.send_image_path(&path).is_err());
        let _ = fs::remove_file(&path);
        assert!(!app.items().iter().any(|item| item.kind == Kind::Mine));
        let last = app.items().last().unwrap();
        assert_eq!(last.kind, Kind::Error);
        match &last.body {
            Body::Text(text) => assert!(text.contains("radio worker is not running")),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn clear_chat_removes_rows_and_bumps_the_epoch() {
        let (mut app, _rx) = test_app();
        app.push_system("one");
        app.push_error("two");
        let epoch = app.chat_epoch();
        app.clear_chat();
        assert!(app.items().is_empty());
        assert_eq!(app.chat_epoch(), epoch + 1);
    }

    #[test]
    fn info_lists_device_link_and_counts() {
        let (mut app, ev_tx, _rx) = test_app_with_events();
        let info = app.info();
        assert_eq!(info.device, "tester");
        assert_eq!(info.node_id, "123456789abcdef0");
        assert_eq!(info.adv_name, "nw-123456789abcdef0");
        assert_eq!(info.link, "SCANNING — NO PEER YET");
        assert_eq!(info.radio, "starting Bluetooth...");
        let labels: Vec<&str> = info.rows().iter().map(|(label, _)| *label).collect();
        for wanted in [
            "DEVICE",
            "NODE ID",
            "ADVERTISEMENT",
            "LINK",
            "RADIO",
            "MESSAGES",
            "IMAGES",
            "VERSION",
        ] {
            assert!(labels.contains(&wanted), "missing {wanted}");
        }
        ev_tx
            .send(LinkEvent::Connected { peer: "bob".into() })
            .unwrap();
        ev_tx
            .send(LinkEvent::Text {
                text: "hello".into(),
            })
            .unwrap();
        app.handle_events();
        app.submit("hi back");
        let info = app.info();
        assert_eq!(info.link, "LINKED TO BOB");
        assert_eq!(info.radio, "linked with bob");
        assert_eq!(info.messages, "1 SENT · 1 RECEIVED");
        assert_eq!(info.images, "0 SENT · 0 RECEIVED");
    }

    #[test]
    fn help_lists_desktop_controls_buttons_and_notes() {
        let help = help_content();
        let controls: Vec<&str> = help.controls.iter().map(|(key, _)| *key).collect();
        assert!(controls.contains(&"Enter"));
        assert!(controls.contains(&"Esc"));
        assert!(controls.contains(&"Ctrl+Q"));
        let buttons: Vec<&str> = help.buttons.iter().map(|(key, _)| *key).collect();
        for wanted in ["[ IMG ]", "[ CLEAR ]", "[ INFO ]", "[ HELP ]"] {
            assert!(buttons.contains(&wanted), "missing {wanted}");
        }
        assert!(help.notes.iter().any(|note| note.contains("memory only")));
        assert!(help.notes.iter().any(|note| note.contains("Drag")));
    }

    #[test]
    fn captions_and_labels_use_plain_text() {
        let item = ChatItem::image(Kind::Peer, "alice", vec![0; 3113], 112, 75);
        assert_eq!(item.label(), "ALICE");
        assert_eq!(
            item.image_caption().as_deref(),
            Some("[IMAGE 112×75 PX · 3.0 KB]")
        );
        assert_eq!(format_kb(900), "0.9 KB");
        assert_eq!(format_kb(12 * 1024 + 300), "12 KB");
        let sys = ChatItem::text(Kind::System, "", "hello");
        assert_eq!(sys.label(), "SYS");
        assert_eq!(sys.kind_class(), "sys");
        assert!(sys.image_caption().is_none());
    }

    #[test]
    fn shutdown_tells_the_radio_worker() {
        let (mut app, mut rx) = test_app();
        app.shutdown();
        match rx.try_recv().unwrap() {
            Outgoing::Shutdown => {}
            other => panic!("unexpected outgoing: {other:?}"),
        }
    }
}
