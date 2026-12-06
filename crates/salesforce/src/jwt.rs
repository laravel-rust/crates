//! The JWT bearer flow's assertion: a JSON Web Token signed with RS256.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::json;

use crate::Error;

/// How long an assertion is valid. Salesforce accepts at most three minutes.
pub(crate) const LIFETIME_SECONDS: i64 = 180;

/// An RSA private key that signs assertions.
pub(crate) struct PrivateKey(RsaKeyPair);

impl PrivateKey {
    /// Read a key from PEM text: PKCS#8 (`BEGIN PRIVATE KEY`), as `openssl req -newkey` writes
    /// it, or PKCS#1 (`BEGIN RSA PRIVATE KEY`).
    pub(crate) fn from_pem(pem: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::InvalidPrivateKey(message.to_owned());

        if pem.contains("ENCRYPTED PRIVATE KEY") || pem.contains("Proc-Type: 4,ENCRYPTED") {
            return Err(invalid(
                "the key is encrypted with a passphrase; write it without one with `openssl pkey -in server.key -out server-plain.key`",
            ));
        }

        let (label, der) = decode_pem(pem).ok_or_else(|| {
            invalid("it isn't PEM text that starts with `-----BEGIN PRIVATE KEY-----`")
        })?;

        let pair = match label.as_str() {
            "PRIVATE KEY" => RsaKeyPair::from_pkcs8(&der),
            "RSA PRIVATE KEY" => RsaKeyPair::from_der(&der),
            other => {
                return Err(Error::InvalidPrivateKey(format!(
                    "a `{other}` isn't an RSA private key"
                )));
            }
        }
        .map_err(|error| {
            Error::InvalidPrivateKey(format!("it isn't a usable RSA key ({error})"))
        })?;

        Ok(Self(pair))
    }

    /// The DER of the key's public half, as PKCS#1 `RSAPublicKey`.
    #[cfg(test)]
    pub(crate) fn public_key(&self) -> Vec<u8> {
        use ring::signature::KeyPair;

        self.0.public_key().as_ref().to_vec()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let mut signature = vec![0; self.0.public().modulus_len()];
        self.0
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                message,
                &mut signature,
            )
            .map_err(|_| Error::InvalidPrivateKey("it couldn't sign the assertion".to_owned()))?;

        Ok(signature)
    }
}

/// The assertion for the JWT bearer flow: issued for the connected app, about the user, for the
/// login server, valid for three minutes from `now` (in seconds since the epoch).
pub(crate) fn assertion(
    key: &PrivateKey,
    client_id: &str,
    username: &str,
    audience: &str,
    now: i64,
) -> Result<String, Error> {
    let header = json!({ "alg": "RS256", "typ": "JWT" });
    let claims = json!({
        "iss": client_id,
        "sub": username,
        "aud": audience,
        "exp": now + LIFETIME_SECONDS,
    });

    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let signature = key.sign(signing_input.as_bytes())?;

    Ok(format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature)
    ))
}

/// The label and the bytes of the first PEM block.
fn decode_pem(pem: &str) -> Option<(String, Vec<u8>)> {
    let start = pem.find("-----BEGIN ")?;
    let rest = &pem[start + "-----BEGIN ".len()..];
    let (label, rest) = rest.split_once("-----")?;
    let end_marker = format!("-----END {label}-----");
    let body = &rest[..rest.find(&end_marker)?];

    let base64: String = body
        .lines()
        .filter(|line| !line.contains(':'))
        .flat_map(str::chars)
        .filter(|character| !character.is_whitespace())
        .collect();

    Some((label.to_owned(), STANDARD.decode(base64).ok()?))
}

#[cfg(test)]
mod tests {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
    use serde_json::Value;

    use super::*;

    /// A 2048-bit key made for these tests with `openssl genpkey -algorithm RSA`.
    pub(crate) const PKCS8: &str = include_str!("../tests/keys/private-key.pem");
    /// The same key, as `openssl rsa -traditional` writes it.
    const PKCS1: &str = include_str!("../tests/keys/private-key-pkcs1.pem");

    fn part(token: &str, index: usize) -> Value {
        let part = token.split('.').nth(index).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    }

    #[test]
    fn an_assertion_carries_the_claims_salesforce_reads() {
        let key = PrivateKey::from_pem(PKCS8).unwrap();
        let token = assertion(
            &key,
            "3MVG9client",
            "integration@example.com",
            "https://login.salesforce.com",
            1_800_000_000,
        )
        .unwrap();

        assert_eq!(token.split('.').count(), 3);
        assert_eq!(part(&token, 0)["alg"], "RS256");
        let claims = part(&token, 1);
        assert_eq!(claims["iss"], "3MVG9client");
        assert_eq!(claims["sub"], "integration@example.com");
        assert_eq!(claims["aud"], "https://login.salesforce.com");
        assert_eq!(claims["exp"], 1_800_000_180);
    }

    #[test]
    fn the_signature_verifies_with_the_public_key() {
        let key = PrivateKey::from_pem(PKCS8).unwrap();
        let token = assertion(&key, "client", "user", "https://test.salesforce.com", 0).unwrap();
        let (signing_input, signature) = token.rsplit_once('.').unwrap();

        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public_key())
            .verify(
                signing_input.as_bytes(),
                &URL_SAFE_NO_PAD.decode(signature).unwrap(),
            )
            .expect("the signature verifies");
    }

    #[test]
    fn pkcs1_keys_read_too() {
        let pkcs1 = PrivateKey::from_pem(PKCS1).unwrap();
        let pkcs8 = PrivateKey::from_pem(PKCS8).unwrap();

        assert_eq!(pkcs1.public_key(), pkcs8.public_key());
    }

    #[test]
    fn what_isnt_a_usable_key_is_refused_clearly() {
        let refused = |pem: &str| match PrivateKey::from_pem(pem) {
            Err(Error::InvalidPrivateKey(message)) => message,
            Err(other) => panic!("unexpected error {other}"),
            Ok(_) => panic!("{pem} was accepted"),
        };

        assert!(refused("not a key").contains("PEM"));
        assert!(
            refused(
                "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----"
            )
            .contains("passphrase")
        );
        assert!(
            refused("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----")
                .contains("CERTIFICATE")
        );
        assert!(
            refused("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----")
                .contains("usable")
        );
    }
}
