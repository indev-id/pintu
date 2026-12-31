//! Secrets at rest, and one-time codes.

use anyhow::{Context, Result};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::XChaCha20Poly1305;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::path::Path;

/// The key of this server. It opens the database, and once more what the database keeps about other systems. It is a file
/// of its own, so a copy of the database alone gives nothing away.
#[derive(Clone)]
pub struct Vault([u8; 32]);

impl Vault {
    pub fn open(data: &Path) -> Result<Vault> {
        let text = match std::env::var("PINTU_KEY") {
            Ok(k) if !k.trim().is_empty() => k,
            _ => {
                let p = data.join("pintu.key");
                if !p.exists() {
                    anyhow::ensure!(!data.join("pintu.db").exists(), "{} is missing, and without it pintu.db can't be read. Put it back from your backup", p.display());
                    pintu_client::config::write_private(&p, hex::encode(pintu_core::random_bytes::<32>()).as_bytes())?;
                }
                std::fs::read_to_string(&p).with_context(|| format!("can't read {}", p.display()))?
            }
        };
        let key = hex::decode(text.trim()).ok().and_then(|b| b.try_into().ok()).context("the key must be 64 characters of hex. Make one with: openssl rand -hex 32")?;
        Ok(Vault(key))
    }

    /// For the database file. A key of its own, so that nothing is encrypted twice with the same one.
    pub fn file_key(&self) -> String {
        self.mac("file", "pintu.db")
    }

    /// `what` ties the secret to its place, so it can't be moved to another one.
    pub fn seal(&self, what: &str, secret: &str) -> String {
        if secret.is_empty() {
            return String::new();
        }
        hex::encode(self.seal_bytes(what, secret.as_bytes()))
    }

    pub fn seal_bytes(&self, what: &str, secret: &[u8]) -> Vec<u8> {
        let nonce = pintu_core::random_bytes::<24>();
        let c = XChaCha20Poly1305::new(&self.0.into());
        let sealed = c.encrypt(&nonce.into(), Payload { msg: secret, aad: what.as_bytes() }).unwrap_or_default();
        [&nonce[..], &sealed].concat()
    }

    pub fn unseal(&self, what: &str, sealed: &str) -> Option<String> {
        String::from_utf8(self.unseal_bytes(what, &hex::decode(sealed).ok()?)?).ok()
    }

    pub fn unseal_bytes(&self, what: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, rest) = sealed.split_first_chunk::<24>()?;
        let c = XChaCha20Poly1305::new(&self.0.into());
        c.decrypt(&(*nonce).into(), Payload { msg: rest, aad: what.as_bytes() }).ok()
    }

    /// A fingerprint that only this server can make. For short codes, whose plain hash would be guessed in no time.
    pub fn mac(&self, what: &str, text: &str) -> String {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.0).unwrap_or_else(|_| unreachable!("any length fits"));
        m.update(what.as_bytes());
        m.update(&[0]);
        m.update(text.as_bytes());
        hex::encode(m.finalize().into_bytes())
    }
}

/// Takes as long for a near miss as for a wild guess.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

pub fn hmac_hex(key: &str, parts: &[&[u8]]) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap_or_else(|_| unreachable!("any length fits"));
    parts.iter().for_each(|p| m.update(p));
    hex::encode(m.finalize().into_bytes())
}

// ---- one-time codes from an authenticator app (RFC 6238)

const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn new_totp() -> String {
    pintu_core::random_text(32, B32)
}

fn base32(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for v in s.bytes().filter_map(|c| B32.iter().position(|b| *b == c.to_ascii_uppercase())) {
        acc = acc << 5 | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

pub fn totp_at(secret: &str, step: i64) -> String {
    let mut m = Hmac::<sha1::Sha1>::new_from_slice(&base32(secret)).unwrap_or_else(|_| unreachable!("any length fits"));
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[o] & 127, h[o + 1], h[o + 2], h[o + 3]]) % 1_000_000;
    format!("{n:06}")
}

/// The step a code belongs to. One step of 30 seconds early or late is fine, but a code never works twice: it must be
/// newer than `last`.
pub fn check_totp(secret: &str, code: &str, last: i64, now_ms: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let step = now_ms / 30_000;
    (step - 1..=step + 1).filter(|s| *s > last).find(|s| same(&totp_at(secret, *s), &code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_the_standard() {
        // The test values of RFC 6238, for the key "12345678901234567890".
        let k = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        for (t, code) in [(59, "287082"), (1111111109, "081804"), (1234567890, "005924"), (20000000000, "353130")] {
            assert_eq!(totp_at(k, t / 30), code);
        }
    }

    #[test]
    fn a_code_works_once_and_not_for_long() {
        let (k, now) = (new_totp(), 1_700_000_000_000);
        let code = totp_at(&k, now / 30_000);
        let step = check_totp(&k, &format!("{} {}", &code[..3], &code[3..]), 0, now).unwrap();
        assert!(check_totp(&k, &code, step, now).is_none());
        assert!(check_totp(&k, &code, 0, now + 30_000).is_some() && check_totp(&k, &code, 0, now + 90_000).is_none());
        assert!(check_totp(&k, "", 0, now).is_none());
    }

    #[test]
    fn secrets_only_open_where_they_belong() {
        let v = Vault([7; 32]);
        let s = v.seal("totp:1", "hello");
        assert_eq!(v.unseal("totp:1", &s).as_deref(), Some("hello"));
        assert!(v.unseal("totp:2", &s).is_none() && Vault([8; 32]).unseal("totp:1", &s).is_none());
        assert_ne!(s, v.seal("totp:1", "hello"));
    }
}
