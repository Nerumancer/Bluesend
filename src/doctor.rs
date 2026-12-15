//! Read-only environment check for Linux/Fedora: `bluesend --check`.
//!
//! It reads a few files under /proc and /sys and asks BlueZ over the system
//! D-Bus whether a radio is usable. It never writes files, loads kernel
//! modules, changes drivers, or edits system settings.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use webbluetooth::{Availability, Bluetooth};

const BLUETOOTH_DIR: &str = "/sys/class/bluetooth";
const RFKILL_DIR: &str = "/sys/class/rfkill";
const DEFAULT_SYSTEM_BUS: &str = "/var/run/dbus/system_bus_socket";

macro_rules! say {
    ($out:expr) => {{
        let _ = writeln!($out);
    }};
    ($out:expr, $($arg:tt)*) => {{
        let _ = writeln!($out, $($arg)*);
    }};
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RfkillEntry {
    name: String,
    soft_blocked: bool,
    hard_blocked: bool,
}

/// What BlueZ says about the radio, separate from any English error text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadioState {
    Ready,
    Off,
    NoAdapter,
    /// The system bus is up, but BlueZ refused access or did not answer.
    Refused,
    /// The system bus socket is missing, or BlueZ timed out.
    NotReachable,
    Resetting,
    Unknown,
}

/// Run the check and return the process exit code: 0 when the radio is ready.
pub fn run() -> i32 {
    let (report, code) = build_report();
    // Write in one go and ignore a closed pipe (`bluesend --check | head`).
    let mut stdout = std::io::stdout().lock();
    match stdout.write_all(report.as_bytes()) {
        Ok(()) => code,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => code,
        Err(e) => {
            eprintln!("bluesend: cannot write report: {e}");
            1
        }
    }
}

fn build_report() -> (String, i32) {
    let mut out = String::new();
    say!(
        out,
        "bluesend {} — environment check (read-only; nothing is changed)\n",
        env!("CARGO_PKG_VERSION")
    );

    let os = read_os_name().unwrap_or_else(|| "unknown".into());
    let kernel =
        read_trim(Path::new("/proc/sys/kernel/osrelease")).unwrap_or_else(|| "unknown".into());
    let session = describe_session();
    let (terminal, truecolor) = describe_terminal();

    say!(out, "System");
    say!(out, "  OS:           {os}");
    say!(out, "  Kernel:       {kernel}");
    say!(out, "  Desktop:      {session}");
    say!(out, "  Terminal:     {terminal}");
    say!(out);

    if !cfg!(target_os = "linux") {
        say!(out, "Bluetooth (Linux / BlueZ)");
        say!(
            out,
            "  This check covers Linux (Fedora). See the platform notes in README for other systems."
        );
        return (out, 0);
    }

    let mut hints: Vec<String> = Vec::new();

    let adapters = list_dir_names(Path::new(BLUETOOTH_DIR));
    say!(out, "Bluetooth (Linux / BlueZ)");
    if adapters.is_empty() {
        say!(out, "  Adapters:     none found in {BLUETOOTH_DIR}");
        hints.push(
            "No Bluetooth adapter found. Bluesend needs a Bluetooth Low Energy adapter.".into(),
        );
    } else {
        say!(out, "  Adapters:     {}", adapters.join(", "));
    }

    let switches = scan_rfkill(Path::new(RFKILL_DIR));
    if switches.is_empty() {
        say!(out, "  Radio switch: no Bluetooth rfkill switch found");
    } else {
        for switch in &switches {
            let state = if switch.hard_blocked {
                "hard-blocked by a hardware switch"
            } else if switch.soft_blocked {
                "soft-blocked (rfkill)"
            } else {
                "unblocked"
            };
            say!(out, "  Radio switch: {} — {state}", switch.name);
            if switch.hard_blocked {
                hints.push(format!(
                    "{} is hard-blocked. Turn Bluetooth on with its hardware switch or firmware setting.",
                    switch.name
                ));
            } else if switch.soft_blocked {
                hints.push(format!(
                    "{} is soft-blocked. Run `rfkill unblock bluetooth`, or turn Bluetooth on in GNOME Settings (GNOME) or the quick panel (DMS on Niri).",
                    switch.name
                ));
            }
        }
    }

    let radio = check_radio();
    let radio_text = match radio {
        RadioState::Ready => "ready — a powered adapter answers BlueZ",
        RadioState::Off => "Bluetooth is turned off",
        RadioState::NoAdapter => "no Bluetooth Low Energy adapter is available",
        RadioState::Refused => "BlueZ refused access or did not answer",
        RadioState::NotReachable => "system D-Bus / BlueZ is not reachable (is bluetoothd running?)",
        RadioState::Resetting => "the adapter is resetting — try again in a moment",
        RadioState::Unknown => "BlueZ reported an unknown adapter state",
    };
    say!(out, "  Radio (D-Bus): {radio_text}");
    match radio {
        RadioState::Ready => {}
        RadioState::Off => hints.push(
            "Bluetooth is off. Turn it on in GNOME Settings → Bluetooth, or in the DMS quick panel on Niri."
                .into(),
        ),
        RadioState::NoAdapter => hints.push(
            "BlueZ reports no usable Bluetooth Low Energy adapter. Check `bluetoothctl show` (read-only) and whether the adapter supports LE."
                .into(),
        ),
        RadioState::Refused => hints.push(
            "BlueZ refused access or did not answer. Run bluesend as your normal user and check `systemctl status bluetooth` (read-only). On systems with an old or custom D-Bus policy, see the Fedora notes in README."
                .into(),
        ),
        RadioState::NotReachable => hints.push(
            "Bluetooth / the system D-Bus is not reachable. Check `systemctl status bluetooth` (read-only)."
                .into(),
        ),
        RadioState::Resetting => hints
            .push("Bluetooth is resetting. Wait a few seconds and run `bluesend --check` again.".into()),
        RadioState::Unknown => hints.push(
            "BlueZ reported an unknown adapter state. Check `systemctl status bluetooth` (read-only)."
                .into(),
        ),
    }

    if !truecolor {
        hints.push(
            "This terminal does not advertise 24-bit colour. Images use true-colour half blocks; GNOME Console/Ptyxis, foot, kitty, alacritty, ghostty and wezterm all support it. If yours does too, set COLORTERM=truecolor."
                .into(),
        );
    }

    say!(out);
    say!(out, "What Bluesend does not touch");
    say!(out, "  - no system-wide install, no background service, no root needed");
    say!(out, "  - no kernel modules, no driver options, no udev rules, no /etc edits");
    say!(out, "  - no pairing or bonding requests, no firewall changes");
    say!(out, "  It only talks to BlueZ on the system D-Bus as your normal user.");
    say!(out, "  When it exits, BlueZ removes its advertisement and GATT service.");
    say!(out);

    if hints.is_empty() {
        say!(
            out,
            "Result: OK — Bluetooth looks ready. Start `bluesend` on both devices."
        );
        (out, 0)
    } else {
        say!(out, "Things to check:");
        for (index, hint) in hints.iter().enumerate() {
            say!(out, "  {}. {hint}", index + 1);
        }
        say!(out);
        say!(out, "Result: not ready yet (see above).");
        (out, 1)
    }
}

fn check_radio() -> RadioState {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return RadioState::Unknown,
    };
    runtime.block_on(async {
        let bluetooth = Bluetooth::new();
        match tokio::time::timeout(Duration::from_secs(6), bluetooth.availability()).await {
            Ok(Ok(())) => RadioState::Ready,
            Ok(Err(Availability::PoweredOff)) => RadioState::Off,
            Ok(Err(Availability::Unsupported)) => RadioState::NoAdapter,
            Ok(Err(Availability::Unauthorized)) => {
                if system_bus_reachable() {
                    RadioState::Refused
                } else {
                    RadioState::NotReachable
                }
            }
            Ok(Err(Availability::Resetting)) => RadioState::Resetting,
            Ok(Err(Availability::Unknown)) => RadioState::Unknown,
            Err(_) => RadioState::NotReachable,
        }
    })
}

/// True when the system D-Bus socket appears to exist. The Bluetooth crate
/// reports both "no bus" and "BlueZ said no" as an authorization error.
fn system_bus_reachable() -> bool {
    if let Ok(address) = std::env::var("DBUS_SYSTEM_BUS_ADDRESS") {
        let mut checked_any = false;
        for part in address.split(';') {
            if let Some(path) = part.trim().strip_prefix("unix:path=") {
                checked_any = true;
                if Path::new(path).exists() {
                    return true;
                }
            }
        }
        if checked_any {
            return false;
        }
    }
    Path::new(DEFAULT_SYSTEM_BUS).exists()
}

fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn parse_os_release(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("PRETTY_NAME=") {
            let value = value.trim().trim_matches('"').trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn read_os_name() -> Option<String> {
    for path in ["/etc/os-release", "/usr/lib/os-release"] {
        if let Ok(text) = fs::read_to_string(path) {
            if let Some(name) = parse_os_release(&text) {
                return Some(name);
            }
        }
    }
    None
}

fn list_dir_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

/// Read Bluetooth switches from an rfkill class directory (normally /sys/class/rfkill).
fn scan_rfkill(dir: &Path) -> Vec<RfkillEntry> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if read_trim(&path.join("type")).as_deref() != Some("bluetooth") {
            continue;
        }
        out.push(RfkillEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            soft_blocked: read_trim(&path.join("soft")).as_deref() == Some("1"),
            hard_blocked: read_trim(&path.join("hard")).as_deref() == Some("1"),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn describe_session() -> String {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|v| !v.trim().is_empty());
    let session_type = std::env::var("XDG_SESSION_TYPE").ok().filter(|v| !v.trim().is_empty());
    let session_desktop = std::env::var("XDG_SESSION_DESKTOP").ok().filter(|v| !v.trim().is_empty());
    let mut parts = Vec::new();
    if let Some(value) = &session_type {
        parts.push(value.clone());
    }
    if let Some(value) = &desktop {
        parts.push(value.clone());
    } else if let Some(value) = &session_desktop {
        parts.push(value.clone());
    }
    if parts.is_empty() {
        "unknown (XDG_SESSION_TYPE / XDG_CURRENT_DESKTOP not set)".into()
    } else {
        parts.join(" / ")
    }
}

fn describe_terminal() -> (String, bool) {
    let term = std::env::var("TERM").ok();
    let colorterm = std::env::var("COLORTERM").ok();
    let truecolor = terminal_has_truecolor(term.as_deref(), colorterm.as_deref());
    let colour = if truecolor {
        "24-bit colour: yes"
    } else {
        "24-bit colour: not advertised"
    };
    (
        format!(
            "TERM={}, COLORTERM={}, {colour}",
            term.as_deref().unwrap_or("(unset)"),
            colorterm.as_deref().unwrap_or("(unset)")
        ),
        truecolor,
    )
}

fn terminal_has_truecolor(term: Option<&str>, colorterm: Option<&str>) -> bool {
    if let Some(value) = colorterm {
        let value = value.to_ascii_lowercase();
        if value.contains("truecolor") || value.contains("24bit") || value == "yes" || value == "true" {
            return true;
        }
    }
    if let Some(value) = term {
        let value = value.to_ascii_lowercase();
        for name in ["kitty", "foot", "wezterm", "ghostty", "alacritty", "contour", "rio"] {
            if value.contains(name) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_os_release() {
        let text = "NAME=Fedora\nPRETTY_NAME=\"Fedora Linux 45 (Workstation Edition)\"\nID=fedora\n";
        assert_eq!(
            parse_os_release(text).as_deref(),
            Some("Fedora Linux 45 (Workstation Edition)")
        );
        assert_eq!(parse_os_release("ID=fedora\n"), None);
        assert_eq!(parse_os_release("PRETTY_NAME=\"\"\n"), None);
    }

    #[test]
    fn detects_truecolor_terminals() {
        assert!(terminal_has_truecolor(Some("xterm-256color"), Some("truecolor")));
        assert!(terminal_has_truecolor(Some("xterm-kitty"), None));
        assert!(terminal_has_truecolor(Some("foot"), None));
        assert!(!terminal_has_truecolor(Some("xterm-256color"), None));
        assert!(!terminal_has_truecolor(None, None));
    }

    #[test]
    fn reads_rfkill_switches_from_a_directory() {
        let base = std::env::temp_dir().join(format!("bluesend-rfkill-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("rfkill0")).unwrap();
        fs::write(base.join("rfkill0/type"), "bluetooth\n").unwrap();
        fs::write(base.join("rfkill0/soft"), "1\n").unwrap();
        fs::write(base.join("rfkill0/hard"), "0\n").unwrap();
        fs::create_dir_all(base.join("rfkill1")).unwrap();
        fs::write(base.join("rfkill1/type"), "wlan\n").unwrap();
        fs::write(base.join("rfkill1/soft"), "0\n").unwrap();

        let entries = scan_rfkill(&base);
        let _ = fs::remove_dir_all(&base);
        assert_eq!(
            entries,
            vec![RfkillEntry {
                name: "rfkill0".into(),
                soft_blocked: true,
                hard_blocked: false,
            }]
        );
    }
}
