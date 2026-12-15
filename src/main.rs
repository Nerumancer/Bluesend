//! Nullwave — a tiny terminal messenger that links two devices over Bluetooth Low Energy.

mod app;
mod ble;
mod doctor;
mod identity;
mod image;
mod link;
mod proto;

use std::io::{IsTerminal, Write};

use tokio::sync::mpsc;

const HELP: &str = "\
nullwave — a tiny terminal messenger over Bluetooth Low Energy

USAGE:
  nullwave            find the other device and start chatting
  nullwave --check    read-only check of Bluetooth, adapter and terminal colour
  nullwave --help     show this help
  nullwave --version  print the version

Run it on both Linux devices. No account, no server, no root.
Primary target: Fedora Linux (GNOME, or Niri with DMS); other Linux systems with BlueZ work too.";

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        run_app();
        return;
    };
    if args.next().is_some() {
        eprintln!("nullwave: too many arguments\n");
        eprintln!("{HELP}");
        std::process::exit(2);
    }
    match first.as_str() {
        "--help" | "-h" => print_stdout(&format!("{HELP}\n")),
        "--version" | "-V" => print_stdout(concat!("nullwave ", env!("CARGO_PKG_VERSION"), "\n")),
        "--check" | "doctor" => std::process::exit(doctor::run()),
        other => {
            eprintln!("nullwave: unknown option `{other}`\n");
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    }
}

/// Print to stdout and ignore a closed pipe, so `nullwave --help | head` is clean.
fn print_stdout(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
}

fn run_app() {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        eprintln!("nullwave is a terminal app. Run it in a terminal, or use `nullwave --check`.");
        std::process::exit(2);
    }

    let identity = identity::Identity::from_device();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (events_tx, events_rx) = mpsc::unbounded_channel();
    ble::spawn(identity.clone(), out_rx, events_tx);

    let mut app = app::App::new(identity, out_tx, events_rx);
    let mut terminal = ratatui::init();
    let result = app::run(&mut terminal, &mut app);
    ratatui::restore();

    if let Err(e) = result {
        eprintln!("nullwave: {e}");
        std::process::exit(1);
    }
}
