//! Device identity: the login user name of this machine and a per-run radio id.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::proto::{sanitize_username, ADV_PREFIX, ADV_ID_HEX};

#[derive(Debug, Clone)]
pub struct Identity {
    /// Display name. It comes from this device, not from an account.
    pub username: String,
    /// Random id for this run. It breaks ties so that only one side connects.
    pub id: u64,
}

impl Identity {
    pub fn from_device() -> Self {
        Self {
            username: device_username(),
            id: random_id(),
        }
    }

    pub fn short_id(&self) -> String {
        format!("{:08x}", (self.id & 0xffff_ffff) as u32)
    }

    /// Name put in the BLE advertisement, e.g. `nw-1a2b3c4d5e6f7788`.
    pub fn adv_name(&self) -> String {
        format!("{ADV_PREFIX}{:016x}", self.id)
    }
}

/// The operating system login name. No account, no sign-up.
pub fn device_username() -> String {
    for key in ["USER", "USERNAME", "LOGNAME"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.trim();
            if !value.is_empty() {
                return sanitize_username(value);
            }
        }
    }
    "user".to_string()
}

fn random_id() -> u64 {
    let mut hasher = RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.write_u128(nanos);
    hasher.write_u32(std::process::id());
    let id = hasher.finish();
    if id == 0 { 1 } else { id }
}

/// Read the peer id out of an advertisement name. Returns `None` for other devices.
pub fn parse_adv_name(name: &str) -> Option<u64> {
    let hex = name.strip_prefix(ADV_PREFIX)?;
    if hex.len() != ADV_ID_HEX {
        return None;
    }
    u64::from_str_radix(hex, 16).ok()
}

/// Tie-break rule: of two peers that both advertise and scan, only the one with
/// the larger id opens the connection. The other one stays on its GATT server.
pub fn should_initiate(my_id: u64, peer_id: u64) -> bool {
    my_id > peer_id
}

/// Whether this device should open a connection to a peer seen in a scan.
/// In scan-only mode (this device could not advertise) any Nullwave peer is
/// fine: the other device can only be waiting on its GATT server.
pub fn should_connect(my_id: u64, peer_id: u64, scan_only: bool) -> bool {
    scan_only || should_initiate(my_id, peer_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adv_name_round_trip() {
        let id = 0x0123_4567_89ab_cdefu64;
        let name = format!("{ADV_PREFIX}{id:016x}");
        assert_eq!(parse_adv_name(&name), Some(id));
        assert_eq!(parse_adv_name("OtherDevice"), None);
        assert_eq!(parse_adv_name("nw-xyz"), None);
    }

    #[test]
    fn exactly_one_side_initiates() {
        for (a, b) in [(1u64, 2u64), (2, 1), (0xdead_beef, 0xfeed_face)] {
            assert_ne!(should_initiate(a, b), should_initiate(b, a));
        }
        assert!(!should_initiate(7, 7));
    }

    #[test]
    fn scan_only_connects_to_any_peer() {
        assert!(should_connect(1, 2, true));
        assert!(!should_connect(1, 2, false));
        assert!(should_connect(2, 1, false));
    }

    #[test]
    fn username_is_sanitized() {
        assert_eq!(sanitize_username("  alice\n"), "alice");
        assert_eq!(sanitize_username(""), "user");
        assert_eq!(sanitize_username("a-very-long-device-login-name-1234567890").chars().count(), 24);
    }
}
