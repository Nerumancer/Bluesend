# Nullwave
An app that allows device 2 device communication via bluetooth so me and my friend can communicate in class even if the school wifi is down.

A tiny standalone messenger that links two devices directly over Bluetooth Low
Energy. It looks like a terminal app but works like a chat app: a top bar, a
status line, a message log, a message box and buttons. It is one small native
Rust program with no browser, no web view, no server and no account. Both
devices do the same thing, and either side can send at any time.

**Primary target: Fedora Linux** (latest release; GNOME or Niri with DMS). The
app runs inside a terminal, so it does not depend on the desktop shell. Other
Linux systems with BlueZ work too.

## What it is
- **One small standalone Rust binary** (about 1.5 MB) with a terminal-style
  interface. It is not a web page or a web app and needs no browser.
- **Name from the device.** Your login user name (`USER`) is your display name.
  There is no sign-up and no profile.
- **Equal peers.** Each device advertises itself and scans for the other at the
  same time. A random node id from the advertisement breaks the tie: the device
  with the larger id opens the connection, the other one accepts it. You never
  pick "host" or "join". Both sides can type and send images at any time.
- **Text and images.** Text is sent as UTF-8. Choose a PNG or JPEG picture with
  the `[ IMG ]` button. An image is shrunk to at most 112 px on its long edge
  and re-encoded as low-quality JPEG (first try: quality 45; falls back to
  smaller sizes if it is still over 10 KB). In a test, a 1.97 MB, 1184×880
  photo became a 3.1 KB, 112×83 JPEG. The receiving terminal draws it inline
  with coloured half-block characters, so it works in any modern terminal.
- **Messaging-app layout with a terminal look.** Dark screen, a top bar with
  your radio address and link state, a status line (`SEARCHING`, `READY`),
  a chat log with `YOU`, peer, `SYS` and `ERROR` rows, a `>` message box with
  a `[ SEND ]` button, and `[ IMG ]`, `[ CLEAR ]`, `[ INFO ]` and `[ HELP ]`
  buttons. Info, help, clear and image panels open on top of the chat with an
  `[ X ]` close button. Mouse clicks and the keyboard both work. There are no
  slash commands to learn.
- **No image generation.** Nullwave only sends the picture you choose with
  `[ IMG ]`. It never creates, downloads or edits pictures.

## Install on Fedora (one command)
Open a terminal and run one line:

```sh
curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh
```

That one line is the whole installation. You do not need to download
anything first.

The installer runs as your normal user and:
- downloads the ready-made Nullwave binary for x86_64 Linux (about 1.5 MB);
- checks its SHA-256 before installing;
- installs it as `~/.local/bin/nullwave`;
- adds `~/.local/bin` to PATH in your shell config (bash, zsh, fish; it
  respects `ZDOTDIR` and `XDG_CONFIG_HOME`);
- runs `nullwave --check` and prints any Bluetooth steps that still need you.

It downloads and installs about **1.5 MB** in total. It does not need Rust,
Cargo, rustup, gcc, `sudo`, or any other package. It changes nothing on the
system: no Bluetooth settings, drivers, kernel modules, udev rules, services
or `/etc/bluetooth` edits. To update Nullwave later, run the same one-line
command again.

Open a new terminal after the install, then run `nullwave` on both devices. If
the check says Bluetooth is off, turn it on in GNOME Settings or the DMS quick
panel.

The prebuilt binary is for x86_64 Linux (Fedora 40 or newer; built against
glibc 2.39). On another CPU type or OS, build from source below.

### Uninstall (one command)
Run this line to remove Nullwave:

```sh
curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh -s -- --uninstall
```

It removes `~/.local/bin/nullwave` and the PATH block the installer added to
your shell config (bash, zsh, fish). The rest of your shell config stays as it
is. Nullwave stores no chat history or settings, so there is nothing else to
remove.

### Other CPU types and OSes (build from source)
The full source code is always in this repository:
https://github.com/Nerumancer/Nullwave. Use this section only when the
prebuilt x86_64 Linux binary cannot run on your machine. The one-line install
above does not need Rust, git, or a compiler.

**Linux with another CPU type** (aarch64, riscv64, loongarch64, ...): the
installer can build and install Nullwave from source:

```sh
curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh -s -- --from-source
```

It needs `rustc` 1.94 or newer, Cargo and a C linker (`cc`). If `cargo
--version` fails, install Rust from https://rustup.rs first and open a new
terminal. The script stops with a clear message when Cargo is missing; it
never installs Rust for you. A source build downloads about 20 MB of Cargo
crates that use around 130 MB on disk. The normal prebuilt install stays at
about 1.5 MB.

On immutable Fedora variants (Silverblue, Kinoite and derivatives), the
one-command installer works as-is because it only writes to your home folder.
For a source build, use a Toolbox or Distrobox container instead of layering
packages on the host.

**Windows 10 (1709) or newer:** install [Rust](https://rustup.rs) 1.94+ with
Cargo and a C linker (Visual Studio Build Tools with the "Desktop development
with C++" workload), then build the same source in PowerShell:

```powershell
git clone https://github.com/Nerumancer/Nullwave.git
cd Nullwave
cargo build --release --locked
.\target\release\nullwave.exe --check
.\target\release\nullwave.exe
```

The Bluetooth library has a Windows backend, but this project has not tested
Windows yet. `--check` checks Linux/BlueZ details only.

**macOS:** the source is here, but this app does not ship a macOS app bundle
or `Info.plist` yet. macOS needs `NSBluetoothAlwaysUsageDescription` in
`Info.plist` before it asks for Bluetooth permission, so `cargo build` alone
is not enough to run it there today.

### Check before you run
`nullwave --check` reads `/etc/os-release`, the kernel version, the desktop and
terminal variables, `/sys/class/bluetooth`, `/sys/class/rfkill` and asks BlueZ
over the system D-Bus one question: is a powered adapter there? It prints hints
and exits with status 1 if something needs attention. It writes no files.

### GNOME and Niri + DMS
- **GNOME**: turn Bluetooth on in Settings → Bluetooth. Run `nullwave` in
  Ptyxis, GNOME Console, gnome-terminal, or any other terminal. They all show
  true-colour half blocks.
- **Niri + DMS**: turn Bluetooth on in the DMS quick panel. Run `nullwave` in
  your terminal (foot, kitty, alacritty, ghostty, wezterm, ...). Nullwave runs
  inside the terminal; it does not use the compositor or the shell.
- **Colour**: images need a terminal with 24-bit colour. `nullwave --check`
  prints whether your terminal advertises it (`COLORTERM=truecolor` is the
  usual sign).

## Does it touch my system?
Nullwave itself runs as your normal user and changes no Bluetooth or system
settings:

- **No system-wide install, no background service, no root needed.** Nullwave
  is one binary. The installer downloads it into `~/.local/bin/nullwave` and
  adds a marked PATH block to your own shell config. Use the uninstall command
  above to remove both.
- **The normal installer needs no root and installs no packages.** It does not
  run `dnf`, `rustup`, or `cargo`. It downloads one 1.5 MB binary and checks
  its SHA-256 before installing. The optional `--from-source` mode needs an
  existing Rust 1.94+ toolchain and builds with Cargo in its normal cache and
  build folder.
- **Nullwave makes no kernel or driver changes.** It loads no kernel modules,
  sets no module options, installs no udev rules, and does not edit
  `/etc/bluetooth/main.conf` or any other system file.
- **No pairing or bonding.** It never asks BlueZ to pair with a device.
- **Only BlueZ over the system D-Bus.** It uses the same Bluetooth service as
  `bluetoothctl`, GNOME Settings and DMS. Current BlueZ (5.88 on Fedora 45)
  lets any local user talk to `org.bluez` by default, so no group change is
  needed. It opens no raw HCI socket and needs no `CAP_NET_RAW`.
- **Clean exit.** When `nullwave` quits or is killed, closing the D-Bus
  connection makes BlueZ remove its advertisement and GATT service.
- **Fallback instead of failing.** If BlueZ refuses the advertising or GATT
  server role, Nullwave keeps going in scan-only mode. The status line shows
  `SCAN ONLY` and `[ INFO ]` → `RADIO` shows the reason. It still connects to
  the other device, which advertises normally.

### Fedora notes
- **Bluetooth is off or blocked**: turn it on in GNOME Settings or the DMS
  quick panel. If `nullwave --check` shows a soft block, `rfkill unblock
  bluetooth` fixes it until the next toggle. Both commands only change the
  radio switch, nothing else.
- **Old BlueZ with kernel 7.0**: Fedora 44 briefly broke BLE advertising for
  every app (`bluetoothctl advertise on` failed) on kernel 7.0.x with bluez
  before 5.87 (Fedora bug 2489100). It was fixed in bluez 5.86-5.fc44 /
  5.87-2.fc43; current Fedora updates ship bluez 5.88. If advertising fails,
  run `sudo dnf upgrade bluez` (or use the scan-only fallback with an updated
  peer on the other side).
- **Other Bluetooth devices** (keyboards, mice, headphones) are untouched.
  Nullwave does not change adapter settings, power state, or device bonds.
- **If `--check` says BlueZ refused access** while `bluetoothd` is running, your
  system has an old or custom D-Bus policy. The traditional fix is optional and
  changes your user's groups: `sudo usermod -aG bluetooth $USER`, then log out
  and back in. Current Fedora does not need this.

## Using it
After the installer, open a new terminal and run this on both devices:

```sh
nullwave
```

If you built it by hand (see [Development](#development)), run
`./target/release/nullwave` instead.

Wait a few seconds. When the two devices find each other, the status line
changes to `READY`, the chat name shows the other device's user name, and a
`SYS link up with <name>` row appears.

The screen works like a small chat app:

- **Top bar**: `NULLWAVE`, your radio address (`nw-...`), the link state
  (`LINKED`, `SCANNING`, `SCAN ONLY` or `RADIO ERROR`), and the `[ INFO ]` and
  `[ HELP ]` buttons.
- **Status line**: `STATUS` (`SEARCHING`, `SCAN ONLY`, `READY` or
  `RADIO ERROR`) and the chat name (`NEW CHAT` or the peer's user name).
- **Chat log**: your messages under `YOU`, the other device's messages under
  its user name, and system or error notes under `SYS` or `ERROR`.
- **Message box**: type after `>` and press `Enter` (or click `[ SEND ]`) to
  send. `[ IMG ]` opens the image panel. `[ CLEAR ]` clears this chat on this
  device.
- **Panels**: `[ INFO ]`, `[ HELP ]`, `[ IMG ]` and `[ CLEAR ]` open small
  panels on top of the chat. Close a panel with `Esc` or its `[ X ]` button.
  Scroll the help and info panels with `↑`/`↓`, `PgUp`/`PgDn` or the mouse
  wheel when the terminal is short.

| Input | Action |
| --- | --- |
| type + `Enter` | send the message |
| `Tab` / `Shift+Tab` | move between the message box and the buttons |
| `Enter` or `Space` on a button | press the focused button |
| mouse click | press any button, or focus the message box |
| `[ IMG ]` | open the image panel; type or paste a PNG/JPEG path, then press `Enter` or `[ SEND ]` |
| `[ CLEAR ]` | ask before clearing the chat on this device |
| `[ INFO ]` | device id, link state, radio state and message counts |
| `[ HELP ]` | list controls and buttons |
| `PgUp` / `PgDn` or mouse wheel | scroll the chat, or the open help/info panel |
| `Esc` | close a panel, or clear the message box |
| `Ctrl+C` | quit Nullwave |

In the image panel you can also drag a file into the terminal window to paste
its path. Only the small compressed copy is sent.

If you press `Enter` while no peer is linked, an `ERROR` row appears and the
message stays in the message box. Press `Enter` again once the other device
is found.

Chats are kept in memory only and disappear when Nullwave closes. There is no
saved history on either device.

## How the link works
- **GATT service** `b1e5e4d2-7c3a-4f6b-9d21-5a8c3e0f4b10`
  - RX characteristic (`...b11`, write): connecting side -> accepting side.
  - TX characteristic (`...b12`, notify): accepting side -> connecting side.
- **Advertisement name** `nw-<16 hex digits>`: the prefix identifies Nullwave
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
  its GATT service), it scans and connects to any Nullwave peer it hears. The
  other device advertises and accepts as usual.

## Images in the terminal
Choose a PNG or JPEG with `[ IMG ]`. Only the compressed copy is sent. It is
decoded when shown and cached per terminal width. The picture is drawn with
`▀` (upper half block): the top pixel is the text colour, the bottom pixel is
the background colour, so one cell shows two pixels. Images never get larger
than 56 columns x 20 rows. The source file stays on the sending device.

## Platform notes
- **Fedora / Linux**: BlueZ with `bluetoothd` running and a working system
  D-Bus. The prebuilt binary is for x86_64 Linux (Fedora 40 or newer); other
  CPU types can use the `--from-source` install command above or build by
  hand (see [Development](#development)). No extra libraries are needed to
  run it (the radio crate is pure Rust).
- **Windows and macOS**: the full source is in this repository and the radio
  crate has backends for both, but Fedora is the supported target now and
  neither OS is tested. Windows: build with Cargo and a C linker (steps
  above). macOS: needs an app bundle with
  `NSBluetoothAlwaysUsageDescription` in `Info.plist`; `cargo build` alone is
  not enough yet.
- **Source on other platforms**: the source compiles for aarch64 Linux,
  aarch64 macOS and x86_64 Windows (compile check only; runtime testing is on
  Fedora Linux).

## Limits
- **Not yet tested on real Bluetooth radios.** The cloud machine used for this
  build has no Bluetooth adapter and no BlueZ. The UI, protocol, image
  pipeline, `--check` and unit tests run there; the two-device link still needs
  a test on two Fedora machines.
- BLE is for small, chat-sized data. A few KB image is fine; large files are
  not. Link speed depends on the two adapters (typically tens of KB/s).
- **No end-to-end encryption yet.** There are no accounts and no server, but
  messages are not encrypted by Nullwave. Link encryption depends on the
  operating system's Bluetooth security. Do not send secrets.

## Project layout
```
LICENSE                           full GPL-3.0 license text
install.sh                        installer: prebuilt binary (1.5 MB) or --from-source; --uninstall; PATH; check
dist/nullwave-0.1.0-linux-x86_64  prebuilt x86_64 Linux binary (about 1.5 MB)
src/main.rs                       entry point, CLI flags, terminal check, wires UI and radio
src/app.rs                        terminal-style app UI: top bar, chat log, message box, panels, mouse and keys
src/ble.rs                        Bluetooth LE: advertise, scan, connect, GATT server/client
src/proto.rs                      packet format, fragmentation, reassembly, UUIDs
src/image.rs                      shrink + JPEG encode, decode, half-block rendering
src/identity.rs                   device user name, node id, advertisement name, tie-break
src/link.rs                       events and commands between the UI and the radio worker
src/doctor.rs                     read-only `--check` for Fedora/Linux
```

## Development
Inside a clone of the repository, you can run the installer locally:
`./install.sh` for the prebuilt binary, `./install.sh --from-source` to build
from source, or `./install.sh --uninstall` to remove Nullwave. These commands
are only for working on the project; the normal install is the one-line curl
command above.

### Build by hand
To build by hand on Fedora or another Linux:

```sh
# 1. Rust. The radio crate needs rustc 1.94 or newer.
#    If `rustc --version` is missing or too old, install rustup:
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"

# 2. A linker, only if `cc --version` fails:
sudo dnf install gcc

# 3. Get the source and build
git clone https://github.com/Nerumancer/Nullwave.git
cd Nullwave
cargo build --release --locked

# 4. Check your machine (read-only, changes nothing)
./target/release/nullwave --check

# 5. Run the app on both devices
./target/release/nullwave
```

To install the built binary, copy it to your PATH:
`install -m 0755 target/release/nullwave ~/.local/bin/nullwave`.

### Tests and release builds
```sh
cargo test                # protocol, image compression, identity, doctor, UI rendering
                          # (also tries real images from /home/defucker/Pictures/Memes when present)
cargo build --release --locked

# Refresh the prebuilt binary used by install.sh. Build it against glibc 2.39
# (for example in an Ubuntu 24.04 container) to keep the Fedora 40+ baseline.
cp target/release/nullwave dist/nullwave-0.1.0-linux-x86_64
sha256sum dist/nullwave-0.1.0-linux-x86_64  # put this hash in install.sh BINARY_SHA256

# Check that the hash in install.sh matches the binary:
grep -q "^BINARY_SHA256=\"$(sha256sum dist/nullwave-0.1.0-linux-x86_64 | cut -d' ' -f1)\"$" install.sh

# On a version bump, rename the file to dist/nullwave-<version>-linux-x86_64
# and update BINARY_NAME (and BINARY_SHA256) in install.sh.
```

## License
Nullwave is licensed under the GNU General Public License version 3 only
(GPL-3.0-only). See [LICENSE](LICENSE) for the full license text.
