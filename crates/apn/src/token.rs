//! The provider token: a short JSON Web Token, signed with the key from Apple, that every
//! request to APNs carries.

use std::fmt;
use std::sync::{Mutex, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde_json::json;

use crate::Error;

/// How long a token is used before a new one is signed, in seconds. APNs refuses a token
/// older than an hour, and refuses a provider that signs new ones more often than every
/// twenty minutes, so one is kept for fifty.
const LIFETIME_SECONDS: i64 = 50 * 60;

/// Signs provider tokens, and keeps the current one.
pub(crate) struct Signer {
    key_id: String,
    team_id: String,
    key: EcdsaKeyPair,
    random: SystemRandom,
    current: Mutex<Option<(String, i64)>>,
}

impl Signer {
    /// A signer for a key in the PEM text of the `.p8` file Apple issues.
    pub(crate) fn new(key_id: String, team_id: String, pem: &str) -> Result<Self, Error> {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8(pem)?, &random)
            .map_err(|_| Error::InvalidKey)?;

        Ok(Self {
            key_id,
            team_id,
            key,
            random,
            current: Mutex::new(None),
        })
    }

    /// The token to send at this moment, given as Unix seconds: the current one while it is
    /// fresh, and a newly signed one otherwise.
    pub(crate) fn token(&self, now: i64) -> Result<String, Error> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some((token, issued_at)) = current.as_ref()
            && (0..LIFETIME_SECONDS).contains(&(now - issued_at))
        {
            return Ok(token.clone());
        }

        let token = self.sign(now)?;
        *current = Some((token.clone(), now));

        Ok(token)
    }

    /// Forget the current token, so that the next request signs a new one. APNs asks for this
    /// when it answers that the token has expired.
    pub(crate) fn forget(&self) {
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn sign(&self, issued_at: i64) -> Result<String, Error> {
        let header = json!({ "alg": "ES256", "kid": self.key_id });
        let claims = json!({ "iss": self.team_id, "iat": issued_at });
        let message = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature = self
            .key
            .sign(&self.random, message.as_bytes())
            .map_err(|_| Error::InvalidKey)?;

        Ok(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

/// The key itself is never printed.
impl fmt::Debug for Signer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Signer")
            .field("key_id", &self.key_id)
            .field("team_id", &self.team_id)
            .finish_non_exhaustive()
    }
}

/// The PKCS#8 bytes inside a PEM file. A key kept in an environment variable often has its
/// line breaks written as `\n`, which are read as line breaks.
fn pkcs8(pem: &str) -> Result<Vec<u8>, Error> {
    let pem = pem.replace("\\n", "\n");

    let body = pem
        .split_once("-----BEGIN PRIVATE KEY-----")
        .and_then(|(_, rest)| rest.split_once("-----END PRIVATE KEY-----"))
        .map(|(body, _)| body)
        .ok_or(Error::InvalidKey)?;
    let encoded: String = body
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();

    STANDARD.decode(encoded).map_err(|_| Error::InvalidKey)
}

#[cfg(test)]
pub(crate) mod tests {
    use ring::signature::{ECDSA_P256_SHA256_FIXED, KeyPair, UnparsedPublicKey};
    use serde_json::Value;

    use super::*;

    /// A new key as Apple would issue it: PKCS#8, as PEM. Also its public half.
    pub(crate) fn generate() -> (String, Vec<u8>) {
        let random = SystemRandom::new();
        let document =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, document.as_ref(), &random)
                .unwrap();

        let encoded = STANDARD.encode(document.as_ref());
        let lines: Vec<&str> = encoded
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        );

        (pem, pair.public_key().as_ref().to_vec())
    }

    fn part(token: &str, index: usize) -> Vec<u8> {
        URL_SAFE_NO_PAD
            .decode(token.split('.').nth(index).unwrap())
            .unwrap()
    }

    #[test]
    fn a_token_is_a_jwt_signed_with_the_key() {
        let (pem, public_key) = generate();
        let signer = Signer::new("ABC123DEFG".into(), "DEF123GHIJ".into(), &pem).unwrap();

        let token = signer.token(1_796_500_000).unwrap();

        assert_eq!(token.split('.').count(), 3);
        assert_eq!(
            serde_json::from_slice::<Value>(&part(&token, 0)).unwrap(),
            json!({ "alg": "ES256", "kid": "ABC123DEFG" })
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&part(&token, 1)).unwrap(),
            json!({ "iss": "DEF123GHIJ", "iat": 1_796_500_000 })
        );

        let signed = &token[..token.rfind('.').unwrap()];
        let signature = part(&token, 2);

        assert_eq!(
            signature.len(),
            64,
            "the two numbers of an ES256 signature, 32 bytes each"
        );
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &public_key)
            .verify(signed.as_bytes(), &signature)
            .expect("the signature matches the key");
    }

    #[test]
    fn a_token_is_reused_for_fifty_minutes() {
        let (pem, _) = generate();
        let signer = Signer::new("ABC123DEFG".into(), "DEF123GHIJ".into(), &pem).unwrap();
        let start = 1_796_500_000;

        let first = signer.token(start).unwrap();

        assert_eq!(signer.token(start + 1).unwrap(), first);
        assert_eq!(signer.token(start + 49 * 60 + 59).unwrap(), first);

        let second = signer.token(start + 50 * 60).unwrap();
        assert_ne!(second, first);
        assert_eq!(signer.token(start + 50 * 60 + 5).unwrap(), second);

        // A clock that went backwards doesn't keep a token from the future.
        assert_ne!(signer.token(start).unwrap(), second);

        // Forgetting the token makes the next request sign a new one.
        let third = signer.token(start + 10).unwrap();
        signer.forget();
        assert_ne!(signer.token(start + 11).unwrap(), third);
    }

    #[test]
    fn a_key_from_an_environment_variable_may_have_escaped_line_breaks() {
        let (pem, _) = generate();
        let one_line = pem.trim_end().replace('\n', "\\n");

        assert!(!one_line.contains('\n'));
        assert!(Signer::new("K".into(), "T".into(), &one_line).is_ok());
    }

    /// Apple's `.p8` files name the curve a second time, inside the key, which the keys
    /// this test generates don't. This builds a key in Apple's exact layout.
    #[test]
    fn a_key_in_apples_own_layout_is_accepted() {
        let random = SystemRandom::new();
        let document =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        let generated = document.as_ref();
        assert_eq!(generated.len(), 138);

        let secret = &generated[36..68];
        let public = &generated[73..138];

        let mut apple = vec![
            0x30, 0x81, 0x93, 0x02, 0x01, 0x00, // PrivateKeyInfo, version 0
            0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
            0x01, // id-ecPublicKey
            0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, // prime256v1
            0x04, 0x79, 0x30, 0x77, 0x02, 0x01, 0x01, 0x04, 0x20, // ECPrivateKey, version 1
        ];
        apple.extend_from_slice(secret);
        apple.extend_from_slice(&[
            0xa0, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01,
            0x07, // the curve again
            0xa1, 0x44, 0x03, 0x42, 0x00, // the public key
        ]);
        apple.extend_from_slice(public);
        assert_eq!(apple.len(), 150);

        let encoded = STANDARD.encode(&apple);
        assert!(encoded.starts_with("MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg"));

        let pem = format!("-----BEGIN PRIVATE KEY-----\n{encoded}\n-----END PRIVATE KEY-----");
        let signer = Signer::new("ABC123DEFG".into(), "DEF123GHIJ".into(), &pem).unwrap();
        let token = signer.token(1_796_500_000).unwrap();

        let signed = &token[..token.rfind('.').unwrap()];
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public)
            .verify(signed.as_bytes(), &part(&token, 2))
            .expect("the signature matches the key");
    }

    /// A key file saved on Windows has carriage returns, and one pasted into a secret
    /// manager may have lost its last line break or gained spaces.
    #[test]
    fn line_endings_and_stray_spaces_dont_matter() {
        let (pem, _) = generate();

        let windows = pem.replace('\n', "\r\n");
        assert!(Signer::new("K".into(), "T".into(), &windows).is_ok());

        let padded = format!("  \n{}\n  ", pem.trim_end());
        assert!(Signer::new("K".into(), "T".into(), &padded).is_ok());
    }

    #[test]
    fn a_key_that_isnt_apples_kind_is_refused() {
        let invalid = |pem: &str| Signer::new("K".into(), "T".into(), pem).unwrap_err();

        assert_eq!(invalid(""), Error::InvalidKey);
        assert_eq!(invalid("not a key"), Error::InvalidKey);
        assert_eq!(
            invalid("-----BEGIN PRIVATE KEY-----\n!!!\n-----END PRIVATE KEY-----"),
            Error::InvalidKey
        );
        assert_eq!(
            invalid("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"),
            Error::InvalidKey
        );
        // The older format OpenSSL writes for EC keys isn't PKCS#8.
        assert_eq!(
            invalid("-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----"),
            Error::InvalidKey
        );
    }

    #[test]
    fn the_key_stays_out_of_debug_output() {
        let (pem, _) = generate();
        let signer = Signer::new("ABC123DEFG".into(), "DEF123GHIJ".into(), &pem).unwrap();
        let token = signer.token(1).unwrap();

        let printed = format!("{signer:?}");

        assert!(printed.contains("ABC123DEFG"));
        assert!(!printed.contains(&token));
        assert!(!printed.contains("PRIVATE"));
    }
}
