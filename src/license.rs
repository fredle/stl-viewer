//! The one-off unlock. A licence key is the buyer's email signed with
//! Ed25519 by the licence server; it is checked here offline against the
//! embedded public key, so the app never phones home.
//!
//! Key format: `STL1.<base64url email>.<base64url signature>`.
//!
//! Viewing, the info panel, measuring and snapshots are always free. Only
//! format conversions are limited, to `FREE_CONVERSIONS_PER_DAY`, and only
//! once a paid tier exists (`BUY_URL` set).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};

/// Where "Buy" sends people. While this is empty the app has no paid tier
/// at all: the limit is off and no Buy or licence UI shows, so a build can
/// never ship a paywall that nobody can pay.
pub const BUY_URL: &str = "";

/// Format conversions a day without a licence.
pub const FREE_CONVERSIONS_PER_DAY: u32 = 3;

/// Public half of the licence server's signing key (base64url, 32 bytes).
/// PLACEHOLDER: replace with the real server's key before setting BUY_URL.
const PUBLIC_KEY: &str = "DXVQdU4IAKXSN-71gmA1dmubPloVhoqUCrKJlYeI47A";

const PREFIX: &str = "STL1";

pub fn paid_tier_enabled() -> bool {
    !BUY_URL.is_empty()
}

/// Returns the licensed email if `key` is genuine.
pub fn verify(key: &str) -> Option<String> {
    let public = URL_SAFE_NO_PAD.decode(PUBLIC_KEY).ok()?;
    verify_with(public.as_slice().try_into().ok()?, key)
}

fn verify_with(public_key: &[u8; 32], key: &str) -> Option<String> {
    // Keys get pasted from emails and web pages: tolerate stray whitespace.
    let key: String = key.chars().filter(|c| !c.is_whitespace()).collect();
    let mut parts = key.split('.');
    let (prefix, email, signature) = (parts.next()?, parts.next()?, parts.next()?);
    if prefix != PREFIX || parts.next().is_some() {
        return None;
    }
    let email = URL_SAFE_NO_PAD.decode(email).ok()?;
    let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
    let signature = Signature::from_slice(&signature).ok()?;
    let verifying_key = VerifyingKey::from_bytes(public_key).ok()?;
    verifying_key.verify_strict(&email, &signature).ok()?;
    String::from_utf8(email).ok()
}

/// Days since 1970, for the daily allowance.
pub fn today() -> u32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (secs / 86_400) as u32
}

/// Conversions used today, given the stored day and count.
pub fn used_today(stored_day: u32, stored_used: u32, today: u32) -> u32 {
    if stored_day == today { stored_used } else { 0 }
}

/// Conversions still allowed today; `None` means no limit.
pub fn conversions_left(used_today: u32, licensed: bool) -> Option<u32> {
    if licensed || !paid_tier_enabled() {
        None
    } else {
        Some(FREE_CONVERSIONS_PER_DAY.saturating_sub(used_today))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn issue(signing_key: &SigningKey, email: &str) -> String {
        let signature = signing_key.sign(email.as_bytes());
        format!(
            "{PREFIX}.{}.{}",
            URL_SAFE_NO_PAD.encode(email),
            URL_SAFE_NO_PAD.encode(signature.to_bytes())
        )
    }

    #[test]
    fn accepts_a_genuine_key_and_returns_the_email() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let public = signing_key.verifying_key().to_bytes();
        let key = issue(&signing_key, "buyer@example.com");
        assert_eq!(verify_with(&public, &key).as_deref(), Some("buyer@example.com"));
        let messy = format!("  {}\n{} ", &key[..20], &key[20..]);
        assert_eq!(verify_with(&public, &messy).as_deref(), Some("buyer@example.com"));
    }

    #[test]
    fn rejects_forged_altered_and_malformed_keys() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let public = signing_key.verifying_key().to_bytes();
        let other = SigningKey::from_bytes(&[8u8; 32]);
        assert_eq!(verify_with(&public, &issue(&other, "a@b.c")), None);
        let key = issue(&signing_key, "a@b.c");
        let signature = key.rsplit('.').next().unwrap();
        let swapped = format!("{PREFIX}.{}.{signature}", URL_SAFE_NO_PAD.encode("z@b.c"));
        assert_eq!(verify_with(&public, &swapped), None);
        // Another app's key prefix is not accepted.
        let mp3 = key.replacen(PREFIX, "MAC1", 1);
        assert_eq!(verify_with(&public, &mp3), None);
        for bad in ["", "STL1", "STL1..", "not a key", &format!("{key}.x")] {
            assert_eq!(verify_with(&public, bad), None, "{bad}");
        }
    }

    #[test]
    fn embedded_public_key_is_well_formed() {
        let bytes = URL_SAFE_NO_PAD.decode(PUBLIC_KEY).unwrap();
        let bytes: [u8; 32] = bytes.as_slice().try_into().unwrap();
        assert!(VerifyingKey::from_bytes(&bytes).is_ok());
        assert_eq!(verify("STL1.YQ.YQ"), None);
    }

    #[test]
    fn daily_allowance() {
        assert_eq!(used_today(100, 2, 100), 2);
        assert_eq!(used_today(99, 3, 100), 0);
        assert_eq!(conversions_left(5, true), None);
        if paid_tier_enabled() {
            assert_eq!(conversions_left(1, false), Some(2));
            assert_eq!(conversions_left(5, false), Some(0));
        } else {
            assert_eq!(conversions_left(5, false), None);
        }
    }
}
