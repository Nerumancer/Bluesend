#!/bin/sh
# Bluesend one-command installer for Fedora/Linux.
#
# In a checkout:
#   ./install.sh
# From GitHub:
#   curl -fsSL https://raw.githubusercontent.com/Nerumancer/Bluesend/main/install.sh | sh
#
# What it does:
#   1. Uses the checkout this script is in, or downloads the source archive.
#   2. Sets up Rust 1.94+ with rustup in ~/.cargo and ~/.rustup if needed.
#   3. Installs gcc with dnf only if the C linker command `cc` is missing.
#   4. Builds the release binary from Cargo.lock.
#   5. Installs it as ~/.local/bin/bluesend.
#   6. Adds ~/.local/bin to PATH in your shell config if needed.
#   7. Runs `bluesend --check` (read-only) and prints next steps.
#
# It does not change Bluetooth settings, drivers, kernel modules, udev rules
# or services. The only optional system package is gcc (for linking).
#
# Overrides (mainly for forks and tests):
#   BLUESEND_ARCHIVE_URL  source tarball URL (default: GitHub main)
#   BLUESEND_BIN_DIR      install folder (default: ~/.local/bin)

set -eu

MIN_RUST="1.94"
ARCHIVE_URL="${BLUESEND_ARCHIVE_URL:-https://github.com/Nerumancer/Bluesend/archive/refs/heads/main.tar.gz}"
HOME_DIR="${HOME:?HOME is not set}"
DEFAULT_BIN_DIR="$HOME_DIR/.local/bin"
BIN_DIR="${BLUESEND_BIN_DIR:-$DEFAULT_BIN_DIR}"
TMP_DIR=""

info() { printf '==> %s\n' "$*"; }
warn() { printf 'bluesend installer: warning: %s\n' "$*" >&2; }
die() { printf 'bluesend installer: error: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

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
        die "curl or wget is needed to download files."
    fi
}

if [ "$(uname -s 2>/dev/null || true)" != "Linux" ]; then
    die "Bluesend runs on Linux (Fedora first). This system is not Linux."
fi

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/bluesend-install.XXXXXX") || die "could not create a temporary folder"

# Find the source: a local checkout first, otherwise the GitHub archive.
SCRIPT_DIR=""
if [ -n "${0:-}" ] && [ -f "$0" ]; then
    SCRIPT_DIR=$(CDPATH= cd "$(dirname "$0")" 2>/dev/null && pwd -P) || SCRIPT_DIR=""
fi

SRC_DIR=""
LOCAL_DIR=""
if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/Cargo.toml" ] && [ -d "$SCRIPT_DIR/src" ] \
    && grep -q '^name = "bluesend"' "$SCRIPT_DIR/Cargo.toml" 2>/dev/null; then
    LOCAL_DIR="$SCRIPT_DIR"
fi

if [ -n "$LOCAL_DIR" ]; then
    SRC_DIR="$LOCAL_DIR"
    info "Using the local Bluesend checkout: $SRC_DIR"
else
    have tar || die "tar is needed to unpack the source archive."
    info "Downloading Bluesend source..."
    download "$ARCHIVE_URL" "$TMP_DIR/source.tar.gz" || die "could not download the source ($ARCHIVE_URL)"
    mkdir -p "$TMP_DIR/source"
    tar -xzf "$TMP_DIR/source.tar.gz" -C "$TMP_DIR/source" || die "could not unpack the downloaded source"
    for candidate in "$TMP_DIR"/source/*; do
        if [ -f "$candidate/Cargo.toml" ] && [ -d "$candidate/src" ]; then
            SRC_DIR="$candidate"
            break
        fi
    done
    [ -n "$SRC_DIR" ] || die "the downloaded archive does not contain the Bluesend source"
    info "Downloaded the Bluesend source."
fi

# Rust 1.94 or newer (needed by the Bluetooth crate).
SELECTED_CARGO=""
SELECTED_RUSTC=""
SELECTED_VERSION=""

version_ok() {
    [ -n "$1" ] && [ -x "$1" ] && [ -n "$2" ] && [ -x "$2" ] || return 1
    vr_ver=$("$2" --version 2>/dev/null | awk 'NR == 1 { print $2 }')
    [ -n "$vr_ver" ] || return 1
    if awk -v have="$vr_ver" -v need="$MIN_RUST" 'BEGIN {
        split(have, h, ".");
        split(need, n, ".");
        exit !((h[1] + 0) > (n[1] + 0) || ((h[1] + 0) == (n[1] + 0) && (h[2] + 0) >= (n[2] + 0)));
    }'; then
        SELECTED_CARGO="$1"
        SELECTED_RUSTC="$2"
        SELECTED_VERSION="$vr_ver"
        return 0
    fi
    return 1
}

setup_rust() {
    info "Rust $MIN_RUST or newer is needed. Setting up Rust with rustup..."
    # Use stable for this install only, without changing the user's default.
    export RUSTUP_TOOLCHAIN=stable
    if [ ! -x "$HOME_DIR/.cargo/bin/rustup" ]; then
        download "https://sh.rustup.rs" "$TMP_DIR/rustup-init.sh" || die "could not download rustup from https://sh.rustup.rs"
        info "Installing rustup in $HOME_DIR/.cargo and $HOME_DIR/.rustup (no root needed)..."
        sh "$TMP_DIR/rustup-init.sh" -y --no-modify-path --profile minimal --default-toolchain stable \
            || die "rustup installation failed"
    fi
    if ! version_ok "$HOME_DIR/.cargo/bin/cargo" "$HOME_DIR/.cargo/bin/rustc"; then
        sr_rustup="$HOME_DIR/.cargo/bin/rustup"
        [ -x "$sr_rustup" ] || die "rustup is not available at $sr_rustup"
        info "Installing the stable Rust toolchain..."
        "$sr_rustup" toolchain install stable --profile minimal || die "rustup could not install the stable toolchain"
    fi
    version_ok "$HOME_DIR/.cargo/bin/cargo" "$HOME_DIR/.cargo/bin/rustc" \
        || die "Rust is set up, but its version is still older than $MIN_RUST"
    info "Rust $SELECTED_VERSION is ready."
}

if ! version_ok "$HOME_DIR/.cargo/bin/cargo" "$HOME_DIR/.cargo/bin/rustc"; then
    version_ok "$(command -v cargo 2>/dev/null || true)" "$(command -v rustc 2>/dev/null || true)" || setup_rust
fi

CARGO_BIN="$SELECTED_CARGO"
export RUSTC="$SELECTED_RUSTC"
CARGO_DIR=$(dirname "$CARGO_BIN")
PATH="$CARGO_DIR:$PATH"
export PATH
info "Using Rust $SELECTED_VERSION."

# Rust links through `cc` on Linux. Install gcc only when that command is missing.
install_linker() {
    info "Rust needs a C linker to link the binary, but the cc command is missing."
    if have dnf; then
        if [ "$(id -u)" -eq 0 ]; then
            info "Installing gcc with dnf..."
            dnf install -y gcc || die "dnf could not install gcc"
        else
            have sudo || die "install gcc (for example: sudo dnf install gcc), then run this installer again"
            info "Installing gcc with dnf. sudo may ask for your password. Only gcc and its dependencies are added."
            sudo dnf install -y gcc || die "could not install gcc. Run 'sudo dnf install gcc' and try again"
        fi
    else
        die "no C linker (cc) was found. Install gcc with your package manager, then run this installer again"
    fi
    have cc || die "gcc was installed, but cc is still missing. Open a new shell and run this installer again"
}

if ! have cc; then
    install_linker
fi

info "Building Bluesend (release, the first build can take a minute)..."
if ! (cd "$SRC_DIR" && "$CARGO_BIN" build --release --locked); then
    die "the Cargo build failed (see the messages above)"
fi

BUILD_DIR="${CARGO_TARGET_DIR:-$SRC_DIR/target}"
case "$BUILD_DIR" in
    /*) ;;
    *) BUILD_DIR="$SRC_DIR/$BUILD_DIR" ;;
esac
BUILT_BIN="$BUILD_DIR/release/bluesend"
[ -x "$BUILT_BIN" ] || die "the build finished, but $BUILT_BIN was not found"

mkdir -p "$BIN_DIR" || die "could not create the install folder $BIN_DIR"
tmp_install="$BIN_DIR/.bluesend.$$.tmp"
if ! install -m 0755 "$BUILT_BIN" "$tmp_install"; then
    rm -f "$tmp_install"
    die "could not copy the binary to $BIN_DIR"
fi
if ! mv -f "$tmp_install" "$BIN_DIR/bluesend"; then
    rm -f "$tmp_install"
    die "could not install $BIN_DIR/bluesend"
fi
INSTALLED_BIN="$BIN_DIR/bluesend"
info "Installed $INSTALLED_BIN ($("$INSTALLED_BIN" --version))"

# Make `bluesend` available in new terminals.
POSIX_PATH_BLOCK='
# Added by the Bluesend installer: put ~/.local/bin on PATH.
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) PATH="$HOME/.local/bin:$PATH"; export PATH ;;
esac
'
FISH_PATH_BLOCK='
# Added by the Bluesend installer: put ~/.local/bin on PATH.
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
    RUN_CMD="bluesend"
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
    info "Bluesend is installed and the check passed."
else
    info "Bluesend is installed, but the check found something to fix (see above)."
fi

printf '\nNext steps:\n'
if [ "$CHECK_STATUS" -ne 0 ]; then
    printf '  1. Fix the items under "Things to check" above.\n'
    printf '  2. Open a new terminal and run: %s\n' "$RUN_CMD"
    printf '  3. Run the same on the other device.\n'
else
    printf '  1. Open a new terminal and run: %s\n' "$RUN_CMD"
    printf '  2. Run the same on the other device.\n'
fi
