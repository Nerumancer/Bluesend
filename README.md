# Nullwave
An app that allows device 2 device communication via bluetooth so me and my friend can communicate in class even if the school wifi is down.

A tiny terminal messenger that links two devices directly over Bluetooth Low
Energy. No server, no account, no host/join screen. Both devices do the same
thing, and either side can send at any time.

**Primary target: Fedora Linux** (latest release; GNOME or Niri with DMS). The
app is a terminal program, so it does not depend on the desktop shell. Other
Linux systems with BlueZ work too.

## What it is
- **One small Rust binary** (about 1.5 MB) with a terminal user interface.
- **Name from the device.** Your login user name (`USER`) is your display name.
  There is no sign-up and no profile.
- **Equal peers.** Each device advertises itself and scans for the other at the
  same time. A random node id from the advertisement breaks the tie: the device
  with the larger id opens the connection, the other one accepts it. You never
  pick "host" or "join". Both sides can type and send images at any time.
- **Text and images.** Text is sent as UTF-8. An image is shrunk to at most
  112 px on its long edge and re-encoded as low-quality JPEG (first try:
  quality 45; falls back to smaller sizes if it is still over 10 KB). In a
  test, a 1.97 MB, 1184×880 photo became a 3.1 KB, 112×83 JPEG. The receiving
  terminal draws it inline with coloured half-block characters, so it works in
  any modern terminal.
- **Terminal look.** Dark screen, green prompt, `user@bluesend ~$` input line,
  amber system notes, cyan peer name, status bar, scrollback.
- **No image generation.** Bluesend only sends the file you point `/img` at. It
  never creates, downloads or edits pictures.

## Install on Fedora (one command)
Open a terminal and run one line:

```sh
curl -fsSL https://raw.githubusercontent.com/Nerumancer/Bluesend/main/install.sh | sh
```

If you already have this folder, run the script in it instead:

```sh
./install.sh
```

The installer runs as your normal user and:
- uses Rust 1.94 or newer, or sets up Rust with rustup in `~/.cargo` and
  `~/.rustup` when needed;
- installs the `gcc` package with `sudo dnf install -y gcc` only if the `cc`
  linker command is missing (`sudo` may ask for your password);
- builds the release binary from the versions pinned in `Cargo.lock`;
- installs it as `~/.local/bin/bluesend`;
- adds `~/.local/bin` to PATH in your shell config (bash, zsh, fish; it
  respects `ZDOTDIR` and `XDG_CONFIG_HOME`);
- runs `bluesend --check` and prints any Bluetooth steps that still need you.

Apart from the optional gcc package and its dependencies, it changes nothing on
the system: no Bluetooth settings, drivers, kernel modules, udev rules,
services or `/etc/bluetooth` edits. For the curl command, run it again to
update; for a local checkout, run `git pull` first, then `./install.sh`. To
remove Bluesend, delete `~/.local/bin/bluesend` and remove the lines marked
"Added by the Bluesend installer" from your shell config.

Open a new terminal after the install, then run `bluesend` on both devices. If
the check says Bluetooth is off, turn it on in GNOME Settings or the DMS quick
panel.

### Manual build (if you prefer)
Fedora ships BlueZ (the Bluetooth service) already. A manual build needs
rustc 1.94 or newer and a C linker (`cc`):

```sh
# 1. Rust. The radio crate needs rustc 1.94 or newer.
#    If `rustc --version` is missing or too old, install rustup:
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"

# 2. A linker, only if `cc --version` fails:
sudo dnf install gcc

# 3. Build
cargo build --release

# 4. Check your machine (read-only, changes nothing)
./target/release/bluesend --check

# 5. Run the app on both devices
./target/release/bluesend
```

On immutable Fedora variants (Silverblue, Kinoite and derivatives), run the
installer or a manual build inside a Toolbox or Distrobox container instead of
layering packages on the host.

### Check before you run
`bluesend --check` reads `/etc/os-release`, the kernel version, the desktop and
terminal variables, `/sys/class/bluetooth`, `/sys/class/rfkill` and asks BlueZ
over the system D-Bus one question: is a powered adapter there? It prints hints
and exits with status 1 if something needs attention. It writes no files.

### GNOME and Niri + DMS
- **GNOME**: turn Bluetooth on in Settings → Bluetooth. Run `bluesend` in
  Ptyxis, GNOME Console, gnome-terminal, or any other terminal. They all show
  true-colour half blocks.
- **Niri + DMS**: turn Bluetooth on in the DMS quick panel. Run `bluesend` in
  your terminal (foot, kitty, alacritty, ghostty, wezterm, ...). Bluesend runs
  inside the terminal; it does not use the compositor or the shell.
- **Colour**: images need a terminal with 24-bit colour. `bluesend --check`
  prints whether your terminal advertises it (`COLORTERM=truecolor` is the
  usual sign).

## Does it touch my system?
Bluesend itself runs as your normal user and changes no Bluetooth or system
settings:

- **No system-wide install, no background service, no root to run it.**
  Bluesend is one binary. The installer copies it to `~/.local/bin/bluesend`
  and adds a marked PATH block to your own shell config. Run it from the build
  folder or copy the binary anywhere else if you prefer. Delete the file to
  remove it.
- **The installer asks for sudo only to install gcc.** Rust and rustup stay in
  your home folder. If `cc` is missing, the installer runs
  `sudo dnf install -y gcc`, which adds the C compiler and the packages it
  needs. It does not upgrade drivers or change Bluetooth settings.
- **Bluesend makes no kernel or driver changes.** It loads no kernel modules,
  sets no module options, installs no udev rules, and does not edit
  `/etc/bluetooth/main.conf` or any other system file.
- **No pairing or bonding.** It never asks BlueZ to pair with a device.
- **Only BlueZ over the system D-Bus.** It uses the same Bluetooth service as
  `bluetoothctl`, GNOME Settings and DMS. Current BlueZ (5.88 on Fedora 45)
  lets any local user talk to `org.bluez` by default, so no group change is
  needed. It opens no raw HCI socket and needs no `CAP_NET_RAW`.
- **Clean exit.** When `bluesend` quits or is killed, closing the D-Bus
  connection makes BlueZ remove its advertisement and GATT service.
- **Fallback instead of failing.** If BlueZ refuses the advertising or GATT
  server role, Bluesend says so in the status line and switches to scan-only
  mode. It still connects to the other device, which advertises normally.

### Fedora notes
- **Bluetooth is off or blocked**: turn it on in GNOME Settings or the DMS
  quick panel. If `bluesend --check` shows a soft block, `rfkill unblock
  bluetooth` fixes it until the next toggle. Both commands only change the
  radio switch, nothing else.
- **Old BlueZ with kernel 7.0**: Fedora 44 briefly broke BLE advertising for
  every app (`bluetoothctl advertise on` failed) on kernel 7.0.x with bluez
  before 5.87 (Fedora bug 2489100). It was fixed in bluez 5.86-5.fc44 /
  5.87-2.fc43; current Fedora updates ship bluez 5.88. If advertising fails,
  run `sudo dnf upgrade bluez` (or use the scan-only fallback with an updated
  peer on the other side).
- **Other Bluetooth devices** (keyboards, mice, headphones) are untouched.
  Bluesend does not change adapter settings, power state, or device bonds.
- **If `--check` says BlueZ refused access** while `bluetoothd` is running, your
  system has an old or custom D-Bus policy. The traditional fix is optional and
  changes your user's groups: `sudo usermod -aG bluetooth $USER`, then log out
  and back in. Current Fedora does not need this.

## Using it
After the installer, open a new terminal and run this on both devices:

```sh
bluesend
```

If you built it by hand, run `./target/release/bluesend` instead.

Wait a few seconds. The status line changes to `● linked to <name>` when the
two devices find each other.

| Input | Action |
| --- | --- |
| type + `Enter` | send the text |
| `/img <path>` | compress and send a PNG or JPEG file |
| `/clear` | clear the chat |
| `/help` | list commands and keys |
| `/quit` or `Ctrl+C` | quit |
| `PgUp` / `PgDn` | scroll the chat |
| `Backspace`, `Delete`, `Left`, `Right`, `Home`, `End` | edit the input line |
| `Esc` | clear the input line |

If you press `Enter` while no peer is linked, the text stays in the input line
and a note says it was not sent. Press `Esc` to clear the line, or press
`Enter` again once a peer connects.

## How the link works
- **GATT service** `b1e5e4d2-7c3a-4f6b-9d21-5a8c3e0f4b10`
  - RX characteristic (`...b11`, write): connecting side -> accepting side.
  - TX characteristic (`...b12`, notify): accepting side -> connecting side.
- **Advertisement name** `bs-<16 hex digits>`: the prefix identifies Bluesend
  and the digits are the node id used for the tie-break.
- **Handshake.** After the link is set up, both sides send a `Hello` with their
  user name and the ATT packet size they can handle. The connecting side's
  value sets the packet size for both directions.
- **Framing.** Every characteristic value is one packet:
  `kind (u8) | msg_id (u8) | index (u16 LE) | total (u16 LE) | data`.
  Messages are split into packets that fit the negotiated ATT payload and are
  joined again by the receiver. A message is capped at 32 KB.
- **Keepalive.** The connecting side writes a tiny ping every 2 seconds when it
  is idle. The other side drops a silent link after 9 seconds.
- **Reconnect.** If the link drops, both sides show a system note and go back
  to advertising and scanning automatically.
- **Scan-only fallback.** If this device cannot advertise (or cannot publish
  its GATT service), it scans and connects to any Bluesend peer it hears. The
  other device advertises and accepts as usual.

## Images in the terminal
Only the compressed copy is sent. It is decoded when shown and cached per
terminal width. The picture is drawn with `▀` (upper half block): the top pixel
is the text colour, the bottom pixel is the background colour, so one cell
shows two pixels. Images never get larger than 56 columns x 20 rows. The
source file stays on the sending device.

## Platform notes
- **Fedora / Linux**: BlueZ with `bluetoothd` running and a working system
  D-Bus. No extra libraries are needed to build or run (the radio crate is
  pure Rust).
- **Windows and macOS**: the radio crate has backends for both, but Fedora is
  the supported target now. macOS needs an app bundle with
  `NSBluetoothAlwaysUsageDescription` in `Info.plist`.

## Limits
- **Not yet tested on real Bluetooth radios.** The cloud machine used for this
  build has no Bluetooth adapter and no BlueZ. The UI, protocol, image
  pipeline, `--check` and unit tests run there; the two-device link still needs
  a test on two Fedora machines.
- BLE is for small, chat-sized data. A few KB image is fine; large files are
  not. Link speed depends on the two adapters (typically tens of KB/s).
- **No end-to-end encryption yet.** There are no accounts and no server, but
  messages are not encrypted by Bluesend. Link encryption depends on the
  operating system's Bluetooth security. Do not send secrets.

## Project layout
```
install.sh       one-command installer: setup, build, install, PATH, check
src/main.rs      entry point, CLI flags, terminal check, wires UI and radio
src/app.rs       terminal UI, input, commands, chat rendering
src/ble.rs       Bluetooth LE: advertise, scan, connect, GATT server/client
src/proto.rs     packet format, fragmentation, reassembly, UUIDs
src/image.rs     shrink + JPEG encode, decode, half-block rendering
src/identity.rs  device user name, node id, advertisement name, tie-break
src/link.rs      events and commands between the UI and the radio worker
src/doctor.rs    read-only `--check` for Fedora/Linux
```

## Development
```sh
cargo test            # protocol, image compression, identity, doctor, UI rendering
                      # (also tries real images from /home/defucker/Pictures/Memes when present)
cargo build --release # small stripped binary
./target/release/bluesend --check
```
