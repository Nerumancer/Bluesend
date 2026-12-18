#!/bin/sh
# Build Nullwave.app for macOS on a Mac.
#
# Run this on macOS. It builds the release binary, wraps it in
# dist/Nullwave.app with Info.plist and the wave icon, and signs the bundle
# ad hoc for use on this Mac. See README ("macOS port (in progress)").
#
# Needs: Xcode Command Line Tools, Rust 1.94 or newer, Homebrew GTK 4 and
# pkgconf. Use --help for the exact install lines.

set -eu

APP="dist/Nullwave.app"
TEMPLATE="macos/Info.plist.in"
ICON_SRC="assets/icon-1024.png"

say() { printf '%s\n' "$*"; }
die() {
    printf 'macos-app.sh: %s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Build Nullwave.app for macOS (dist/Nullwave.app).

USAGE:
  ./macos-app.sh                     build for this Mac's CPU and make the .app
  ./macos-app.sh --target <triple>   build for aarch64-apple-darwin (Apple Silicon)
                                     or x86_64-apple-darwin (Intel); needs that
                                     Rust target and GTK 4 libraries for the CPU
  ./macos-app.sh --help              show this help

NEEDS (on the Mac):
  Xcode Command Line Tools    xcode-select --install
  Rust 1.94 or newer          https://rustup.rs
  Homebrew GTK 4 and pkgconf  brew install gtk4 pkgconf

The app loads GTK 4 from Homebrew at run time, so keep the Homebrew gtk4
package installed. The bundle is signed ad hoc, for use on this Mac only.
It is not signed or notarized for other people. See README.
EOF
}

TARGET=""
while [ $# -gt 0 ]; do
    case "$1" in
        --help | -h)
            usage
            exit 0
            ;;
        --target)
            [ $# -ge 2 ] || die "--target needs a CPU triple; see --help"
            TARGET="$2"
            shift 2
            ;;
        --target=*)
            TARGET="${1#--target=}"
            shift
            ;;
        *)
            usage >&2
            die "unknown option: $1"
            ;;
    esac
done

case "$TARGET" in
    "" | aarch64-apple-darwin | x86_64-apple-darwin) ;;
    *)
        die "--target must be aarch64-apple-darwin or x86_64-apple-darwin (got: $TARGET)"
        ;;
esac

if [ "$(uname -s 2>/dev/null || true)" != "Darwin" ]; then
    die "this script builds the macOS Nullwave.app and must run on macOS. On Linux use ./install.sh; see README."
fi

SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd)
cd "$SCRIPT_DIR"

[ -f Cargo.toml ] || die "run this script from a Nullwave source checkout (Cargo.toml not found in $SCRIPT_DIR)"
[ -f "$TEMPLATE" ] || die "missing $TEMPLATE"
[ -f "$ICON_SRC" ] || die "missing $ICON_SRC"

command -v cargo >/dev/null 2>&1 || die "Cargo and Rust 1.94 or newer are needed. Install Rust from https://rustup.rs, open a new terminal, then run this script again."
if ! xcode-select -p >/dev/null 2>&1; then
    die "the Xcode Command Line Tools are needed. Run: xcode-select --install, then run this script again."
fi
command -v sips >/dev/null 2>&1 || die "sips (macOS) is needed to build the app icon"
command -v iconutil >/dev/null 2>&1 || die "iconutil (macOS) is needed to build the app icon"
command -v plutil >/dev/null 2>&1 || die "plutil (macOS) is needed to check Info.plist"

command -v brew >/dev/null 2>&1 || die "Homebrew GTK 4 is needed. Install Homebrew from https://brew.sh, run: brew install gtk4 pkgconf, then run this script again."
BREW_PREFIX=$(brew --prefix 2>/dev/null || true)
[ -n "$BREW_PREFIX" ] || die "brew --prefix failed; check your Homebrew install"
PATH="$BREW_PREFIX/bin:$PATH"
export PATH
PKG_CONFIG_PATH="$BREW_PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export PKG_CONFIG_PATH
command -v pkg-config >/dev/null 2>&1 || die "pkg-config (from pkgconf) is needed. Run: brew install gtk4 pkgconf"
pkg-config --exists gtk4 2>/dev/null || die "GTK 4 development files were not found. Run: brew install gtk4 pkgconf"
GTK_VERSION=$(pkg-config --modversion gtk4 2>/dev/null || true)
if ! awk -F. -v v="$GTK_VERSION" 'BEGIN { split(v, a, "."); exit !((a[1] + 0 > 4) || (a[1] + 0 == 4 && a[2] + 0 >= 12)) }'; then
    die "GTK 4.12 or newer is needed (Homebrew has $GTK_VERSION). Run: brew upgrade gtk4"
fi

VERSION=$(awk -F'"' '/^\[package\]/ { p = 1; next } /^\[/ { p = 0 } p && /^version[[:space:]]*=/ { print $2; exit }' Cargo.toml)
[ -n "$VERSION" ] || die "cannot read the version from Cargo.toml"

if [ -n "$TARGET" ]; then
    say "Building Nullwave $VERSION for $TARGET..."
    cargo build --release --locked --target "$TARGET"
    BINARY="target/$TARGET/release/nullwave"
else
    say "Building Nullwave $VERSION for this Mac's CPU..."
    cargo build --release --locked
    BINARY="target/release/nullwave"
fi
[ -f "$BINARY" ] || die "the build finished but $BINARY is missing"

say "Making $APP..."
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BINARY" "$APP/Contents/MacOS/Nullwave"
chmod 0755 "$APP/Contents/MacOS/Nullwave"

# Info.plist: bundle id, version and the Bluetooth usage text macOS requires.
sed "s/@VERSION@/$VERSION/g" "$TEMPLATE" > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null || die "Info.plist failed plutil -lint"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Icon: build Nullwave.icns from the 1024 px PNG with the macOS tools.
WORK=$(mktemp -d "${TMPDIR:-/tmp}/nullwave-icon.XXXXXX")
trap 'rm -rf "$WORK"' 0 1 2 15
ICONSET="$WORK/Nullwave.iconset"
mkdir -p "$ICONSET"
make_icon() {
    sips -z "$1" "$1" "$ICON_SRC" --out "$ICONSET/$2" >/dev/null
}
make_icon 16 icon_16x16.png
make_icon 32 icon_16x16@2x.png
make_icon 32 icon_32x32.png
make_icon 64 icon_32x32@2x.png
make_icon 128 icon_128x128.png
make_icon 256 icon_128x128@2x.png
make_icon 256 icon_256x256.png
make_icon 512 icon_256x256@2x.png
make_icon 512 icon_512x512.png
make_icon 1024 icon_512x512@2x.png
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Nullwave.icns"
[ -f "$APP/Contents/Resources/Nullwave.icns" ] || die "iconutil did not make Nullwave.icns"
rm -rf "$WORK"

# Ad-hoc signature for this Mac. Not for distribution.
SIGNED=no
if command -v codesign >/dev/null 2>&1; then
    say "Signing the bundle ad hoc for this Mac..."
    if codesign --force --sign - "$APP"; then
        SIGNED=yes
    fi
fi

say ""
say "Built $APP (Nullwave $VERSION, GTK $GTK_VERSION from $BREW_PREFIX)."
say "Bundle size: $(du -sh "$APP" | awk '{print $1}')"
if [ "$SIGNED" = yes ]; then
    say "Signed ad hoc for this Mac only (not for distribution)."
else
    say "Note: ad-hoc signing did not run or failed; the bundle is unsigned."
fi
say ""
say "Start it with:  open \"$SCRIPT_DIR/$APP\""
say "On first start macOS asks for Bluetooth permission. Allow Nullwave in"
say "System Settings -> Privacy & Security -> Bluetooth."
