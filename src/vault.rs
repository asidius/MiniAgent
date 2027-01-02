//! Password protection for the logs, and masking of secrets.
//! Records are sealed with a public key, so logging never needs the password.
//! The private key is locked with the password and only the log page opens it.
use aes_gcm::{aead::{Aead, AeadCore, OsRng}, Aes256Gcm, KeyInit};
use base64::{engine::general_purpose::STANDARD, Engine};
use p256::{ecdh::EphemeralSecret, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, sync::LazyLock};

pub const ROUNDS: u32 = 600_000;

/// A new key pair, the private half locked with `password`.
pub fn create(password: &str) -> Value {
    let secret = SecretKey::random(&mut OsRng);
    let public = secret.public_key().to_encoded_point(false);
    let mut salt = [0u8; 16];
    aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut OsRng, &mut salt);
    let key = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), &salt, ROUNDS);
    let iv = Aes256Gcm::generate_nonce(&mut OsRng);
    let locked = Aes256Gcm::new(&key.into()).encrypt(&iv, secret.to_jwk_string().as_bytes()).expect("encrypt");
    json!({"public": STANDARD.encode(public.as_bytes()), "salt": STANDARD.encode(salt), "iv": STANDARD.encode(iv),
        "locked": STANDARD.encode(locked), "rounds": ROUNDS})
}

pub struct Sealer {
    cipher: Aes256Gcm,
    /// The one-off public key that lets the private key find `cipher` again.
    sender: String,
    /// Records sealed with this key, so no nonce repeats.
    count: std::sync::atomic::AtomicU64,
}

impl Sealer {
    pub fn new(key: &Value) -> Option<Sealer> {
        let public = PublicKey::from_sec1_bytes(&STANDARD.decode(key["public"].as_str()?).ok()?).ok()?;
        let once = EphemeralSecret::random(&mut OsRng);
        let shared = once.diffie_hellman(&public);
        let cipher = Aes256Gcm::new(&Sha256::digest(shared.raw_secret_bytes()));
        Some(Sealer { cipher, sender: STANDARD.encode(once.public_key().to_encoded_point(false).as_bytes()), count: Default::default() })
    }

    pub fn seal(&self, text: &str) -> Value {
        let mut iv = aes_gcm::Nonce::from(<[u8; 12]>::default());
        iv[..8].copy_from_slice(&self.count.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_be_bytes());
        aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut OsRng, &mut iv[8..]);
        let data = self.cipher.encrypt(&iv, text.as_bytes()).expect("encrypt");
        json!({"e": self.sender, "n": STANDARD.encode(iv), "c": STANDARD.encode(data)})
    }
}

static SECRETS: LazyLock<Vec<(regex::Regex, &str)>> = LazyLock::new(|| {
    [
        (r"-----BEGIN [A-Z ]*PRIVATE KEY-----(?s:.)*?(-----END [A-Z ]*PRIVATE KEY-----|$)", "[private key]"),
        (r"\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AIza[A-Za-z0-9_-]{30,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[A-Z0-9]{16})", "[key]"),
        (r"\d{8,10}:[A-Za-z0-9_-]{35}", "[bot token]"),
        (r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+", "[token]"),
        (r"(?i)\b(bearer|basic) +[A-Za-z0-9._~+/=-]{8,}", "$1 [hidden]"),
        (r"(://[^/\s:@]+:)[^/\s@]+@", "${1}[hidden]@"),
        // name=value, name: value, "name": "value" (also inside escaped JSON) and --name value
        (r#"(?i)((?:password|passwd|pwd|passcode|secret|token|api[_-]?key|authorization|cookie)[A-Za-z0-9_-]*(?:\\*["'])?(?:\s*[:=]\s*|\s+(?:\\*["'])?)(?:\\*["'])?)([^\s"'\\,;&}\[]{4,})"#, "${1}[hidden]"),
    ]
    .into_iter()
    .map(|(pattern, with)| (regex::Regex::new(pattern).expect("pattern"), with))
    .collect()
});

/// Hide what looks like a password, key or token. A pattern match, so it can miss some.
pub fn mask(text: &str) -> String {
    SECRETS.iter().fold(Cow::Borrowed(text), |t, (re, with)| match re.replace_all(&t, *with) {
        Cow::Borrowed(_) => t,
        Cow::Owned(new) => Cow::Owned(new),
    }).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_secrets() {
        for secret in ["sk-ant-api03-abcdefghijklmnop", "password=hunter22", r#"{"api_key": "abcd1234efgh"}"#, r#"\"token\":\"zzzz9999\""#,
            "Authorization: Bearer abcdef123456", "https://me:s3cretpw@host.test", "--password hunter22", "123456789:AAAbbbCCCdddEEEfffGGGhhhIIIjjjKKKll"] {
            let out = mask(secret);
            for leak in ["abcdefghijklmnop", "hunter22", "abcd1234", "zzzz9999", "abcdef123456", "s3cretpw", "AAAbbbCCC"] {
                assert!(!out.contains(leak), "{secret} -> {out}");
            }
        }
        assert_eq!(mask("open steam and check the weather"), "open steam and check the weather");
    }
}
