//! Desktop launcher and app icon installation for the current user.
//!
//! On Linux, `nullwave --install-desktop` writes a `.desktop` entry and the
//! Nullwave icons under `~/.local/share` (or `$XDG_DATA_HOME`), and
//! `--uninstall-desktop` removes those files again. Nothing outside the user's
//! data folder is touched. Other systems (macOS, Windows) have no freedesktop
//! launcher; there the two commands print a short note and exit with status 1.
//! On macOS, `macos-app.sh` builds the `.app` bundle instead.

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;

/// Application id, desktop file name and icon theme name.
pub const APP_ID: &str = "io.github.nerumancer.Nullwave";

#[cfg(target_os = "linux")]
const DESKTOP_FILE: &str = "io.github.nerumancer.Nullwave.desktop";

#[cfg(target_os = "linux")]
const ICON_SVG: &str = include_str!("../assets/icon.svg");
#[cfg(target_os = "linux")]
const ICON_256: &[u8] = include_bytes!("../assets/icon-256.png");
#[cfg(target_os = "linux")]
const ICON_128: &[u8] = include_bytes!("../assets/icon-128.png");
#[cfg(target_os = "linux")]
const ICON_64: &[u8] = include_bytes!("../assets/icon-64.png");
#[cfg(target_os = "linux")]
const ICON_48: &[u8] = include_bytes!("../assets/icon-48.png");

#[cfg(target_os = "linux")]
pub fn data_home() -> PathBuf {
    match std::env::var("XDG_DATA_HOME") {
        Ok(value) if value.starts_with('/') => PathBuf::from(value),
        _ => {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join(".local/share")
        }
    }
}

/// Quote a program path for the `Exec=` line of a desktop entry.
#[cfg(target_os = "linux")]
fn quote_exec(path: &str) -> String {
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

#[cfg(target_os = "linux")]
pub fn desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=Nullwave\n\
GenericName=Bluetooth Messenger\n\
Comment=Message another device directly over Bluetooth Low Energy\n\
Exec={}\n\
Icon={APP_ID}\n\
Terminal=false\n\
Categories=Network;Chat;InstantMessaging;\n\
Keywords=bluetooth;ble;chat;messenger;p2p;offline;\n\
StartupNotify=true\n",
        quote_exec(exec)
    )
}

#[cfg(target_os = "linux")]
pub fn desktop_file_path(data: &Path) -> PathBuf {
    data.join("applications").join(DESKTOP_FILE)
}

/// Icon files as (relative path under the data folder, bytes).
#[cfg(target_os = "linux")]
fn icon_files() -> Vec<(PathBuf, &'static [u8])> {
    let mut files = Vec::new();
    let mut push = |dir: &str, name: String, bytes: &'static [u8]| {
        files.push((
            PathBuf::from("icons/hicolor")
                .join(dir)
                .join("apps")
                .join(name),
            bytes,
        ));
    };
    push("scalable", format!("{APP_ID}.svg"), ICON_SVG.as_bytes());
    push("256x256", format!("{APP_ID}.png"), ICON_256);
    push("128x128", format!("{APP_ID}.png"), ICON_128);
    push("64x64", format!("{APP_ID}.png"), ICON_64);
    push("48x48", format!("{APP_ID}.png"), ICON_48);
    files
}

#[cfg(target_os = "linux")]
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Install the launcher entry and icons into `data` (a user data folder).
#[cfg(target_os = "linux")]
pub fn install_into(data: &Path, exec: &str) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    let entry_path = desktop_file_path(data);
    write_file(&entry_path, desktop_entry(exec).as_bytes())?;
    written.push(entry_path);
    for (relative, bytes) in icon_files() {
        let path = data.join(relative);
        write_file(&path, bytes)?;
        written.push(path);
    }
    refresh_caches(data);
    Ok(written)
}

/// Remove the launcher entry and icons from `data`. Returns the files removed.
#[cfg(target_os = "linux")]
pub fn uninstall_from(data: &Path) -> Result<Vec<PathBuf>, String> {
    let mut removed = Vec::new();
    let entry_path = desktop_file_path(data);
    if entry_path.exists() {
        fs::remove_file(&entry_path)
            .map_err(|e| format!("cannot remove {}: {e}", entry_path.display()))?;
        removed.push(entry_path);
    }
    for (relative, _) in icon_files() {
        let path = data.join(relative);
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
            removed.push(path);
        }
    }
    // Remove empty folders we may have created, deepest first. Failure is fine.
    let mut dirs: Vec<PathBuf> = Vec::new();
    dirs.push(data.join("icons/hicolor/scalable/apps"));
    dirs.push(data.join("icons/hicolor/256x256/apps"));
    dirs.push(data.join("icons/hicolor/128x128/apps"));
    dirs.push(data.join("icons/hicolor/64x64/apps"));
    dirs.push(data.join("icons/hicolor/48x48/apps"));
    for dir in dirs {
        let _ = fs::remove_dir(&dir);
    }
    if !removed.is_empty() {
        refresh_caches(data);
    }
    Ok(removed)
}

/// Best-effort icon cache refresh for desktop shells that use one.
#[cfg(target_os = "linux")]
fn refresh_caches(data: &Path) {
    let icon_root = data.join("icons/hicolor");
    if icon_root.is_dir() {
        let _ = Command::new("gtk-update-icon-cache")
            .arg("-f")
            .arg("-q")
            .arg("-t")
            .arg(&icon_root)
            .status();
    }
    let apps = data.join("applications");
    if apps.is_dir() {
        let _ = Command::new("update-desktop-database")
            .arg("-q")
            .arg(&apps)
            .status();
    }
}

/// Entry point for `nullwave --install-desktop` on Linux.
#[cfg(target_os = "linux")]
pub fn install_cli() -> i32 {
    let exec = match std::env::current_exe() {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(error) => {
            eprintln!("nullwave: cannot find the program path: {error}");
            return 1;
        }
    };
    let data = data_home();
    match install_into(&data, &exec) {
        Ok(files) => {
            println!("Installed the Nullwave launcher and icon:");
            for path in files {
                println!("  {}", path.display());
            }
            0
        }
        Err(error) => {
            eprintln!("nullwave: {error}");
            1
        }
    }
}

/// Entry point for `nullwave --uninstall-desktop` on Linux.
#[cfg(target_os = "linux")]
pub fn uninstall_cli() -> i32 {
    let data = data_home();
    match uninstall_from(&data) {
        Ok(files) => {
            if files.is_empty() {
                println!(
                    "No Nullwave launcher or icons were installed in {}.",
                    data.display()
                );
            } else {
                println!("Removed the Nullwave launcher and icon:");
                for path in files {
                    println!("  {}", path.display());
                }
            }
            0
        }
        Err(error) => {
            eprintln!("nullwave: {error}");
            1
        }
    }
}

/// Entry point for `nullwave --install-desktop` on non-Linux systems.
#[cfg(not(target_os = "linux"))]
pub fn install_cli() -> i32 {
    eprintln!(
        "nullwave: --install-desktop adds a Linux desktop entry and icons. This system is not Linux; on macOS, run ./macos-app.sh in the source folder to build Nullwave.app (see README)."
    );
    1
}

/// Entry point for `nullwave --uninstall-desktop` on non-Linux systems.
#[cfg(not(target_os = "linux"))]
pub fn uninstall_cli() -> i32 {
    eprintln!(
        "nullwave: --uninstall-desktop removes a Linux desktop entry and icons. This system is not Linux; there is nothing to remove."
    );
    1
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn temp_data(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nullwave-desktop-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn desktop_entry_has_launcher_fields() {
        let entry = desktop_entry("/home/me/.local/bin/nullwave");
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("Name=Nullwave\n"));
        assert!(entry.contains("Exec=\"/home/me/.local/bin/nullwave\"\n"));
        assert!(entry.contains("Icon=io.github.nerumancer.Nullwave\n"));
        assert!(entry.contains("Terminal=false\n"));
        assert!(entry.contains("Categories=Network;Chat;InstantMessaging;\n"));
    }

    #[test]
    fn exec_path_with_spaces_is_quoted() {
        let entry = desktop_entry("/home/a b/nullwave");
        assert!(entry.contains("Exec=\"/home/a b/nullwave\""));
    }

    #[test]
    fn install_and_uninstall_round_trip() {
        let data = temp_data("roundtrip");
        let files = install_into(&data, "/home/me/.local/bin/nullwave").unwrap();
        assert_eq!(files.len(), 6);
        let entry = desktop_file_path(&data);
        assert!(entry.exists());
        assert!(
            fs::read_to_string(&entry)
                .unwrap()
                .contains("Icon=io.github.nerumancer.Nullwave")
        );
        let icon_dir = data.join("icons/hicolor");
        assert!(
            icon_dir
                .join("scalable/apps/io.github.nerumancer.Nullwave.svg")
                .exists()
        );
        assert!(
            icon_dir
                .join("256x256/apps/io.github.nerumancer.Nullwave.png")
                .exists()
        );
        assert!(
            icon_dir
                .join("128x128/apps/io.github.nerumancer.Nullwave.png")
                .exists()
        );
        assert!(
            icon_dir
                .join("64x64/apps/io.github.nerumancer.Nullwave.png")
                .exists()
        );
        assert!(
            icon_dir
                .join("48x48/apps/io.github.nerumancer.Nullwave.png")
                .exists()
        );
        assert_eq!(
            fs::read(icon_dir.join("256x256/apps/io.github.nerumancer.Nullwave.png")).unwrap(),
            ICON_256
        );
        assert_eq!(
            fs::read(icon_dir.join("scalable/apps/io.github.nerumancer.Nullwave.svg")).unwrap(),
            ICON_SVG.as_bytes()
        );

        let removed = uninstall_from(&data).unwrap();
        assert_eq!(removed.len(), 6);
        assert!(!entry.exists());
        assert!(
            !icon_dir
                .join("256x256/apps/io.github.nerumancer.Nullwave.png")
                .exists()
        );
        assert!(
            !icon_dir
                .join("scalable/apps/io.github.nerumancer.Nullwave.svg")
                .exists()
        );
        // A second uninstall is harmless.
        assert!(uninstall_from(&data).unwrap().is_empty());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn macos_plist_template_matches_the_app() {
        // macos-app.sh fills in @VERSION@; the rest must match the app id,
        // the executable name and the icon name used by the script.
        let plist = include_str!("../macos/Info.plist.in");
        let id_entry = format!("<key>CFBundleIdentifier</key>\n\t<string>{APP_ID}</string>");
        assert!(plist.contains(&id_entry));
        assert!(plist.contains("<key>CFBundleExecutable</key>\n\t<string>Nullwave</string>"));
        assert!(plist.contains("<key>CFBundleIconFile</key>\n\t<string>Nullwave</string>"));
        assert!(plist.contains("<key>CFBundlePackageType</key>\n\t<string>APPL</string>"));
        assert!(
            plist.contains("<key>CFBundleShortVersionString</key>\n\t<string>@VERSION@</string>")
        );
        assert!(plist.contains("<key>CFBundleVersion</key>\n\t<string>@VERSION@</string>"));
        assert!(plist.contains("<key>NSBluetoothAlwaysUsageDescription</key>\n\t<string>"));
    }

    #[test]
    fn embedded_icons_are_valid_png_files() {
        for (_, bytes) in icon_files() {
            if bytes.starts_with(b"\x89PNG") {
                assert!(bytes.len() > 200);
            } else {
                assert!(std::str::from_utf8(bytes).unwrap().contains("<svg"));
            }
        }
    }
}
