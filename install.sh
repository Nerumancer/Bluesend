#!/bin/sh
# Nullwave installer for Linux (desktop app, GTK 4).
#
# Normal install (prebuilt x86_64 binary, about 1.4 MB; no Rust needed):
#   ./install.sh
#   curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh
#
# Source install (other Linux CPU types; needs Rust 1.94 or newer):
#   ./install.sh --from-source
#   curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh -s -- --from-source
#
# Uninstall (removes the app-menu entry, icons, binary and PATH block):
#   ./install.sh --uninstall
#   curl -fsSL https://raw.githubusercontent.com/Nerumancer/Nullwave/main/install.sh | sh -s -- --uninstall
#
# What it does:
#   1. Gets the prebuilt binary (checkout or download) or builds it from source.
#   2. Checks the SHA-256 of a prebuilt binary before installing it.
#   3. Installs it as ~/.local/bin/nullwave.
#   4. Adds ~/.local/bin to PATH in your shell config if needed.
#   5. Runs `nullwave --install-desktop` to add the "Nullwave" app-menu entry
#      and the wave icons under ~/.local/share (or $XDG_DATA_HOME).
#   6. Runs `nullwave --check` (read-only) and prints next steps.
#
# Nullwave is a desktop app and needs the GTK 4.12+ runtime (`gtk4` on Fedora;
# GNOME Workstation already has it). The normal install uses no Rust, Cargo,
# rustup, gcc or sudo and downloads about 1.4 MB. --from-source builds Cargo
# crates (tens of MB download, a few hundred MB disk) and needs rustc 1.94+,
# Cargo, a C linker, pkg-config and GTK 4.12+ development files (`gtk4-devel`
# on Fedora, `libgtk-4-dev` on Debian/Ubuntu). Neither mode installs packages
# or changes Bluetooth settings, drivers, kernel modules, udev rules or services.
#
# Overrides (mainly for forks and tests):
#   NULLWAVE_BINARY_URL  prebuilt binary URL (default: GitHub main)
#   NULLWAVE_SOURCE_URL  source archive URL (default: GitHub main)
#   NULLWAVE_BIN_DIR     install folder (default: ~/.local/bin)

set -eu

BINARY_NAME="nullwave-0.1.0-linux-x86_64"
BINARY_SHA256="b311c8bf33bdaa72d8e09cae9ca264c6615f74bbe3f2ae0b086b962e14603567"
DEFAULT_BINARY_URL="https://raw.githubusercontent.com/Nerumancer/Nullwave/main/dist/$BINARY_NAME"
DEFAULT_SOURCE_URL="https://github.com/Nerumancer/Nullwave/archive/refs/heads/main.tar.gz"
HOME_DIR="${HOME:?HOME is not set}"
MODE="binary"
DEFAULT_BIN_DIR="$HOME_DIR/.local/bin"
BIN_DIR="${NULLWAVE_BIN_DIR:-$DEFAULT_BIN_DIR}"
TMP_DIR=""

info() { printf '==> %s\n' "$*"; }
warn() { printf 'nullwave installer: warning: %s\n' "$*" >&2; }
die() { printf 'nullwave installer: error: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
    printf '%s\n' \
        "Usage: install.sh [--from-source | --uninstall]" \
        "" \
        "With no option, install the prebuilt x86_64 Linux binary (about 1.4 MB; no Rust needed)." \
        "  --from-source   build and install from source with Cargo (any Linux CPU; needs Rust 1.94+ and GTK 4 dev files)" \
        "  --uninstall     remove the app-menu entry, icons, Nullwave and the PATH block the installer added" \
        "  -h, --help      show this help"
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --from-source|--source) MODE="source" ;;
        --uninstall|--remove) MODE="uninstall" ;;
        -h|--help) usage; exit 0 ;;
        *)
            printf 'nullwave installer: error: unknown option: %s\n\n' "$1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

cleanup() {
    if [ -n "${TMP_DIR:-}" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
}
trap cleanup 0
trap 'exit 1' HUP INT TERM

download() {
    dl_url="$1"
    dl_out="$2"
    if have curl; then
        curl -fsSL "$dl_url" -o "$dl_out"
    elif have wget; then
        wget -qO "$dl_out" "$dl_url"
    else
        die "curl or wget is needed to download the Nullwave files."
    fi
}

PATH_MARKER='# Added by the Nullwave installer: put ~/.local/bin on PATH.'

# Remove the PATH block that the installer added to a shell config file.
# Other lines in the file are kept as they are.
remove_path_block() {
    rb_file="$1"
    [ -f "$rb_file" ] || return 1
    rb_tmp=$(mktemp "${TMP_DIR:-/tmp}/nullwave-rc.XXXXXX") || return 1
    if ! awk -v marker="$PATH_MARKER" '
        BEGIN { inblock = 0; blanks = 0 }
        $0 == marker { inblock = 1; blanks = 0; next }
        inblock {
            if ($0 == "esac" || $0 == "end") inblock = 0
            next
        }
        $0 == "" { blanks++; next }
        {
            while (blanks > 0) { print ""; blanks-- }
            print
        }
        END { if (inblock) exit 1 }
    ' "$rb_file" > "$rb_tmp"; then
        rm -f "$rb_tmp"
        return 1
    fi
    # Empty output is valid when the block was the only content of the file.
    # The marker check below catches any failed removal.
    # The marker must be gone after a successful removal.
    if grep -qF "$PATH_MARKER" "$rb_tmp" 2>/dev/null; then
        rm -f "$rb_tmp"
        return 1
    fi
    if ! cat "$rb_tmp" > "$rb_file"; then
        rm -f "$rb_tmp"
        return 1
    fi
    rm -f "$rb_tmp"
    return 0
}

if [ "$MODE" = "uninstall" ]; then
    TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/nullwave-uninstall.XXXXXX") || die "could not create a temporary folder"
    REMOVED_SOMETHING=0

    # Remove the launcher entry and icons first, while the binary can still run.
    DATA_HOME_DIR="${XDG_DATA_HOME:-}"
    case "$DATA_HOME_DIR" in
        /*) ;;
        *) DATA_HOME_DIR="$HOME_DIR/.local/share" ;;
    esac
    DESKTOP_ENTRY="$DATA_HOME_DIR/applications/io.github.nerumancer.Nullwave.desktop"
    ICON_SCALABLE="$DATA_HOME_DIR/icons/hicolor/scalable/apps/io.github.nerumancer.Nullwave.svg"
    if [ -e "$DESKTOP_ENTRY" ] || [ -e "$ICON_SCALABLE" ]; then
        DESKTOP_DONE=0
        if [ -x "$BIN_DIR/nullwave" ] && "$BIN_DIR/nullwave" --uninstall-desktop >/dev/null 2>&1; then
            DESKTOP_DONE=1
        else
            # Fallback when the binary cannot run (for example without GTK 4).
            rm -f "$DESKTOP_ENTRY" "$ICON_SCALABLE" \
                "$DATA_HOME_DIR/icons/hicolor/256x256/apps/io.github.nerumancer.Nullwave.png" \
                "$DATA_HOME_DIR/icons/hicolor/128x128/apps/io.github.nerumancer.Nullwave.png" \
                "$DATA_HOME_DIR/icons/hicolor/64x64/apps/io.github.nerumancer.Nullwave.png" \
                "$DATA_HOME_DIR/icons/hicolor/48x48/apps/io.github.nerumancer.Nullwave.png"
            for icon_size in scalable 256x256 128x128 64x64 48x48; do
                rmdir "$DATA_HOME_DIR/icons/hicolor/$icon_size/apps" 2>/dev/null || true
            done
            DESKTOP_DONE=1
        fi
        if [ "$DESKTOP_DONE" -eq 1 ]; then
            info "Removed the Nullwave app-menu entry and icons."
            REMOVED_SOMETHING=1
        fi
    fi

    if [ -e "$BIN_DIR/nullwave" ]; then
        rm -f "$BIN_DIR/nullwave" || die "could not remove $BIN_DIR/nullwave"
        info "Removed $BIN_DIR/nullwave"
        REMOVED_SOMETHING=1
    fi
    rmdir "$BIN_DIR" 2>/dev/null || true

    case "${XDG_CONFIG_HOME:-}" in
        /*) CONFIG_HOME="$XDG_CONFIG_HOME" ;;
        *) CONFIG_HOME="$HOME_DIR/.config" ;;
    esac
    case "${ZDOTDIR:-}" in
        /*) ZSH_RC="$ZDOTDIR/.zshrc" ;;
        *) ZSH_RC="$HOME_DIR/.zshrc" ;;
    esac
    FISH_RC="$CONFIG_HOME/fish/config.fish"

    for rc_file in "$HOME_DIR/.bashrc" "$HOME_DIR/.bash_profile" "$HOME_DIR/.bash_login" "$HOME_DIR/.profile" "$ZSH_RC" "$FISH_RC"; do
        if [ -f "$rc_file" ] && grep -qF "$PATH_MARKER" "$rc_file" 2>/dev/null; then
            if remove_path_block "$rc_file"; then
                info "Removed the PATH block from $rc_file"
                REMOVED_SOMETHING=1
            else
                warn "could not update $rc_file; remove the block under \"$PATH_MARKER\" yourself."
            fi
        fi
    done

    printf '\n'
    if [ "$REMOVED_SOMETHING" -eq 0 ]; then
        info "Nullwave was not installed for this user; nothing to remove."
    else
        info "Nullwave is uninstalled. Open a new terminal to refresh PATH."
    fi
    exit 0
fi

if [ "$(uname -s 2>/dev/null || true)" != "Linux" ]; then
    if [ "$MODE" = "source" ]; then
        die "the source installer supports Linux only. On macOS or Windows, see the platform notes in README and build by hand."
    fi
    die "Nullwave runs on Linux (Fedora first). This system is not Linux. On macOS, see the macOS port notes in README; on other systems, build by hand (see README)."
fi

ARCH=$(uname -m 2>/dev/null || true)
if [ "$MODE" = "binary" ]; then
    case "$ARCH" in
        x86_64)
            ;;
        *)
            die "the prebuilt binary is only for x86_64 Linux. This machine is ${ARCH:-unknown}. Re-run with --from-source to build from source (needs Rust 1.94 or newer), or see README."
            ;;
    esac
fi

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/nullwave-install.XXXXXX") || die "could not create a temporary folder"

# Find a checkout next to this script, if there is one.
SCRIPT_DIR=""
if [ -n "${0:-}" ] && [ -f "$0" ]; then
    SCRIPT_DIR=$(CDPATH= cd "$(dirname "$0")" 2>/dev/null && pwd -P) || SCRIPT_DIR=""
fi

STAGED_BIN="$TMP_DIR/nullwave"
if [ "$MODE" = "source" ]; then
    info "Building Nullwave from source for $ARCH Linux (needs Rust 1.94 or newer, a C linker, pkg-config and GTK 4 dev files)."
    # Check the toolchain first, before downloading or unpacking anything.
    have cargo || die "building from source needs Cargo and rustc 1.94 or newer. Install Rust from https://rustup.rs, open a new terminal, then run this again. The default x86_64 Linux install needs no Rust."
    RUSTC_VERSION=$(rustc --version 2>/dev/null || true)
    if [ -z "$RUSTC_VERSION" ] || ! printf '%s\n' "$RUSTC_VERSION" | awk '
        {
            if ($1 == "rustc" && $2 ~ /^[0-9]+\.[0-9]+/) {
                split($2, v, ".")
                if (v[1] > 1 || (v[1] == 1 && v[2] + 0 >= 94)) exit 0
            }
            exit 1
        }
    '; then
        die "building from source needs rustc 1.94 or newer (found: ${RUSTC_VERSION:-none}). Install Rust from https://rustup.rs, open a new terminal, then run this again."
    fi
    have pkg-config || die "building from source needs pkg-config and the GTK 4.12+ development files. On Fedora: sudo dnf install gcc pkgconf-pkg-config gtk4-devel. On Debian/Ubuntu: sudo apt install build-essential pkg-config libgtk-4-dev."
    if ! pkg-config --atleast-version=4.12 gtk4 2>/dev/null; then
        die "building from source needs the GTK 4.12 or newer development files (gtk4-devel on Fedora, libgtk-4-dev on Debian/Ubuntu). The default x86_64 Linux install needs no Rust or dev packages."
    fi

    SOURCE_DIR=""
    if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/Cargo.toml" ] && [ -d "$SCRIPT_DIR/src" ] \
        && [ -z "${NULLWAVE_SOURCE_URL:-}" ]; then
        SOURCE_DIR="$SCRIPT_DIR"
        info "Using the source in this checkout: $SOURCE_DIR"
    else
        have tar || die "tar is needed to unpack the source archive."
        SOURCE_URL="${NULLWAVE_SOURCE_URL:-$DEFAULT_SOURCE_URL}"
        SOURCE_TAR="$TMP_DIR/nullwave-source.tar.gz"
        info "Downloading the Nullwave source archive..."
        download "$SOURCE_URL" "$SOURCE_TAR" || die "could not download the Nullwave source archive ($SOURCE_URL)"
        mkdir -p "$TMP_DIR/src" || die "could not create a temporary folder for the source"
        tar -xzf "$SOURCE_TAR" -C "$TMP_DIR/src" || die "could not unpack the source archive"
        for source_candidate in "$TMP_DIR/src"/*; do
            if [ -d "$source_candidate" ] && [ -f "$source_candidate/Cargo.toml" ] && [ -d "$source_candidate/src" ]; then
                SOURCE_DIR="$source_candidate"
                break
            fi
        done
        [ -n "$SOURCE_DIR" ] || die "the source archive did not contain Cargo.toml and src/."
        info "Unpacked the source archive."
    fi

    info "Running cargo build --release --locked (downloads crates and can take a few minutes)..."
    if ! ( cd "$SOURCE_DIR" && CARGO_TARGET_DIR="$SOURCE_DIR/target" cargo build --release --locked ); then
        die "the source build failed. Check the output above. It needs Rust 1.94 or newer, a C linker (cc), pkg-config, GTK 4.12+ development files (gtk4-devel on Fedora, libgtk-4-dev on Debian/Ubuntu), and access to crates.io (or a cached copy)."
    fi
    BUILT_BIN="$SOURCE_DIR/target/release/nullwave"
    [ -f "$BUILT_BIN" ] || die "cargo finished, but $BUILT_BIN was not found."
    cp "$BUILT_BIN" "$STAGED_BIN" || die "could not copy the built binary"
    info "Build finished."
else
    # A checkout next to this script has the binary already; otherwise download it.
    LOCAL_BINARY=""
    if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/dist/$BINARY_NAME" ]; then
        LOCAL_BINARY="$SCRIPT_DIR/dist/$BINARY_NAME"
    fi
    if [ -n "$LOCAL_BINARY" ] && [ -z "${NULLWAVE_BINARY_URL:-}" ]; then
        info "Using the prebuilt binary in this checkout: $LOCAL_BINARY"
        cp "$LOCAL_BINARY" "$STAGED_BIN" || die "could not copy the prebuilt binary"
    else
        BINARY_URL="${NULLWAVE_BINARY_URL:-$DEFAULT_BINARY_URL}"
        info "Downloading the Nullwave binary (about 1.4 MB)..."
        download "$BINARY_URL" "$STAGED_BIN" || die "could not download the Nullwave binary ($BINARY_URL)"
    fi

    # Check the prebuilt binary before anything is installed.
    if have sha256sum; then
        SHA_LINE=$(sha256sum "$STAGED_BIN") || die "could not read the binary checksum"
    elif have shasum; then
        SHA_LINE=$(shasum -a 256 "$STAGED_BIN") || die "could not read the binary checksum"
    else
        die "sha256sum is needed to verify the download. Install coreutils and try again."
    fi
    ACTUAL_SHA256=${SHA_LINE%% *}
    if [ "$ACTUAL_SHA256" != "$BINARY_SHA256" ]; then
        die "the binary failed the SHA-256 check (expected $BINARY_SHA256, got $ACTUAL_SHA256). Nothing was installed."
    fi
    info "Checksum verified."
fi

# Make sure the new binary can run before replacing an existing install.
chmod 0755 "$STAGED_BIN" || die "could not prepare the binary"
if [ "$MODE" = "source" ]; then
    STAGED_RUN_ERROR="the built binary cannot run on this system. Nothing was installed."
else
    STAGED_RUN_ERROR="this binary cannot run on this system. It needs x86_64 Linux (Fedora 40 or newer, glibc 2.39) and the GTK 4.12 or newer runtime (on Fedora: sudo dnf install gtk4). Nothing was installed."
fi
STAGED_VERSION=$("$STAGED_BIN" --version 2>/dev/null) || die "$STAGED_RUN_ERROR"
case "$STAGED_VERSION" in
    "nullwave "*) ;;
    *) die "the binary did not report a Nullwave version (got: $STAGED_VERSION). Nothing was installed." ;;
esac

mkdir -p "$BIN_DIR" || die "could not create the install folder $BIN_DIR"
tmp_install="$BIN_DIR/.nullwave.$$.tmp"
if ! install -m 0755 "$STAGED_BIN" "$tmp_install"; then
    rm -f "$tmp_install"
    die "could not copy the binary to $BIN_DIR"
fi
if ! mv -f "$tmp_install" "$BIN_DIR/nullwave"; then
    rm -f "$tmp_install"
    die "could not install $BIN_DIR/nullwave"
fi
INSTALLED_BIN="$BIN_DIR/nullwave"
info "Installed $INSTALLED_BIN ($STAGED_VERSION)"

# Add the app-menu entry and icons for this user.
if "$INSTALLED_BIN" --install-desktop >/dev/null 2>&1; then
    info "Added the Nullwave app-menu entry and icons."
else
    warn "could not add the app-menu entry and icons; run: $INSTALLED_BIN --install-desktop"
fi

# Make `nullwave` available in new terminals.
POSIX_PATH_BLOCK='
# Added by the Nullwave installer: put ~/.local/bin on PATH.
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) PATH="$HOME/.local/bin:$PATH"; export PATH ;;
esac
'
FISH_PATH_BLOCK='
# Added by the Nullwave installer: put ~/.local/bin on PATH.
if not contains "$HOME/.local/bin" $PATH
    set -gx PATH "$HOME/.local/bin" $PATH
end
'

ensure_path_file() {
    ep_file="$1"
    ep_block="$2"
    if [ -f "$ep_file" ] && grep -Eq '^[[:space:]]*[^#[:space:]].*\.local/bin' "$ep_file" 2>/dev/null; then
        info "$ep_file already sets ~/.local/bin; left unchanged."
        return 0
    fi
    ep_dir=$(dirname "$ep_file")
    if ! mkdir -p "$ep_dir" 2>/dev/null; then
        warn "could not create $ep_dir"
        return 0
    fi
    if ! printf '%s\n' "$ep_block" >> "$ep_file" 2>/dev/null; then
        warn "could not update $ep_file; add \$HOME/.local/bin to PATH yourself."
        return 0
    fi
    info "Added ~/.local/bin to PATH in $ep_file (for new terminals)."
}

sources_bashrc() {
    grep -v '^[[:space:]]*#' "$1" 2>/dev/null \
        | grep -Eq '(^|[;&|[:space:]])(source|\.)[[:space:]]+.*\.bashrc'
}

case "${XDG_CONFIG_HOME:-}" in
    /*) CONFIG_HOME="$XDG_CONFIG_HOME" ;;
    *) CONFIG_HOME="$HOME_DIR/.config" ;;
esac
case "${ZDOTDIR:-}" in
    /*) ZSH_RC="$ZDOTDIR/.zshrc" ;;
    *) ZSH_RC="$HOME_DIR/.zshrc" ;;
esac
FISH_RC="$CONFIG_HOME/fish/config.fish"

if [ "$BIN_DIR" = "$DEFAULT_BIN_DIR" ]; then
    RUN_CMD="nullwave"
    if [ -f "$HOME_DIR/.bashrc" ] || have bash; then
        ensure_path_file "$HOME_DIR/.bashrc" "$POSIX_PATH_BLOCK"
    fi
    BASH_LOGIN=""
    for login_file in "$HOME_DIR/.bash_profile" "$HOME_DIR/.bash_login" "$HOME_DIR/.profile"; do
        if [ -f "$login_file" ]; then
            BASH_LOGIN="$login_file"
            break
        fi
    done
    if [ -n "$BASH_LOGIN" ] && ! sources_bashrc "$BASH_LOGIN"; then
        ensure_path_file "$BASH_LOGIN" "$POSIX_PATH_BLOCK"
    fi
    if [ -f "$ZSH_RC" ] || have zsh; then
        ensure_path_file "$ZSH_RC" "$POSIX_PATH_BLOCK"
    fi
    if [ -f "$FISH_RC" ] || have fish; then
        ensure_path_file "$FISH_RC" "$FISH_PATH_BLOCK"
    fi
else
    RUN_CMD="$INSTALLED_BIN"
    warn "installed to $BIN_DIR, which is not ~/.local/bin; add it to PATH yourself"
fi

PATH="$BIN_DIR:$PATH"
export PATH

printf '\n'
info "Checking this machine (read-only)..."
printf '\n'
CHECK_STATUS=0
"$INSTALLED_BIN" --check || CHECK_STATUS=$?

printf '\n'
if [ "$CHECK_STATUS" -eq 0 ]; then
    info "Nullwave is installed and the check passed."
else
    info "Nullwave is installed, but the check found something to fix (see above)."
fi

printf '\nNext steps:\n'
if [ "$CHECK_STATUS" -ne 0 ]; then
    printf '  1. Fix the items under "Things to check" above.\n'
    printf '  2. Open a new terminal and run: %s\n' "$RUN_CMD"
    printf '  3. Run the same command on the other device.\n'
else
    printf '  1. Open a new terminal and run: %s\n' "$RUN_CMD"
    printf '  2. Run the same command on the other device.\n'
fi
