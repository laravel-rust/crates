//! The service account's assertion: a JSON Web Token signed with RS256, which Google's token
//! endpoint trades for an access token.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Map, Value, json};

use crate::Error;

/// How long an assertion is valid. Google accepts at most an hour after it was issued.
pub(crate) const LIFETIME_SECONDS: i64 = 3600;

/// The grant type of the JWT bearer flow.
pub(crate) const JWT_GRANT: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";

/// An RSA private key that signs assertions.
pub(crate) struct PrivateKey(RsaKeyPair);

impl PrivateKey {
    /// Read a key from PEM text: PKCS#8 (`BEGIN PRIVATE KEY`), as Google writes it in a service
    /// account's JSON key, or PKCS#1 (`BEGIN RSA PRIVATE KEY`).
    pub(crate) fn from_pem(pem: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::InvalidServiceAccount(message.to_owned());

        if pem.contains("ENCRYPTED PRIVATE KEY") || pem.contains("Proc-Type: 4,ENCRYPTED") {
            return Err(invalid("its private key is encrypted with a passphrase"));
        }

        let (label, der) = decode_pem(pem).ok_or_else(|| {
            invalid(
                "its `private_key` isn't PEM text that starts with `-----BEGIN PRIVATE KEY-----`",
            )
        })?;

        let pair = match label.as_str() {
            "PRIVATE KEY" => RsaKeyPair::from_pkcs8(&der),
            "RSA PRIVATE KEY" => RsaKeyPair::from_der(&der),
            other => {
                return Err(Error::InvalidServiceAccount(format!(
                    "its `private_key` is a `{other}`, not an RSA private key"
                )));
            }
        }
        .map_err(|error| {
            Error::InvalidServiceAccount(format!(
                "its `private_key` isn't a usable RSA key ({error})"
            ))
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
            .map_err(|_| {
                Error::InvalidServiceAccount(
                    "its private key couldn't sign the assertion".to_owned(),
                )
            })?;

        Ok(signature)
    }
}

/// What an assertion says.
pub(crate) struct Claims<'a> {
    /// The service account's email address.
    pub(crate) issuer: &'a str,
    /// The scopes, separated by spaces.
    pub(crate) scope: &'a str,
    /// The token endpoint.
    pub(crate) audience: &'a str,
    /// The user to act as, through domain-wide delegation.
    pub(crate) subject: Option<&'a str>,
    /// Seconds since the epoch.
    pub(crate) now: i64,
}

/// The assertion: issued by the service account, for the token endpoint, with the scopes, and
/// valid for an hour from `now`, as Google's auth libraries write it. The header names the
/// key's ID, so that Google checks the signature with the right public key.
pub(crate) fn assertion(
    key: &PrivateKey,
    key_id: Option<&str>,
    claims: &Claims<'_>,
) -> Result<String, Error> {
    let mut header = Map::new();
    header.insert("alg".to_owned(), json!("RS256"));
    header.insert("typ".to_owned(), json!("JWT"));
    if let Some(key_id) = key_id.filter(|id| !id.is_empty()) {
        header.insert("kid".to_owned(), json!(key_id));
    }

    let mut payload = json!({
        "iss": claims.issuer,
        "scope": claims.scope,
        "aud": claims.audience,
        "iat": claims.now,
        "exp": claims.now + LIFETIME_SECONDS,
    });
    if let Some(subject) = claims.subject {
        payload["sub"] = json!(subject);
    }

    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(Value::Object(header).to_string()),
        URL_SAFE_NO_PAD.encode(payload.to_string())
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
pub(crate) mod tests {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    use super::*;

    /// A 2048-bit key made for these tests, as PKCS#8 PEM.
    pub(crate) const KEY_PEM: &str = include_str!("../tests/keys/test-key.pem");

    /// A service account's JSON key, as Google Cloud's console writes one, made from the test key
    /// and made-up values when the tests run, so that no file of the crate is one.
    pub(crate) fn key_json() -> String {
        json!({
            "type": "service_account",
            "project_id": "example-test",
            "private_key_id": "test-key-1",
            "private_key": KEY_PEM,
            "client_email": "sheets-tests@example.test",
            "client_id": "test-client",
            "token_uri": "https://oauth2.googleapis.com/token",
        })
        .to_string()
    }

    pub(crate) fn test_key() -> PrivateKey {
        PrivateKey::from_pem(KEY_PEM).unwrap()
    }

    fn part(token: &str, index: usize) -> Value {
        let part = token.split('.').nth(index).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    }

    #[test]
    fn an_assertion_carries_the_claims_google_reads() {
        let token = assertion(
            &test_key(),
            Some("0123456789abcdef"),
            &Claims {
                issuer: "sheets@example.test",
                scope: "https://www.googleapis.com/auth/spreadsheets https://www.googleapis.com/auth/drive",
                audience: "https://oauth2.googleapis.com/token",
                subject: Some("someone@example.com"),
                now: 1_800_000_000,
            },
        )
        .unwrap();

        assert_eq!(token.split('.').count(), 3);
        let header = part(&token, 0);
        assert_eq!(header["alg"], "RS256");
        assert_eq!(header["kid"], "0123456789abcdef");

        let claims = part(&token, 1);
        assert_eq!(claims["iss"], "sheets@example.test");
        assert_eq!(claims["aud"], "https://oauth2.googleapis.com/token");
        assert_eq!(claims["iat"], 1_800_000_000);
        assert_eq!(claims["exp"], 1_800_003_600);
        assert_eq!(claims["sub"], "someone@example.com");
        assert!(claims["scope"].as_str().unwrap().ends_with("/auth/drive"));
    }

    #[test]
    fn without_a_subject_or_a_key_id_neither_is_written() {
        let token = assertion(
            &test_key(),
            None,
            &Claims {
                issuer: "a@b.example.test",
                scope: "s",
                audience: "https://oauth2.googleapis.com/token",
                subject: None,
                now: 0,
            },
        )
        .unwrap();

        assert!(part(&token, 0).get("kid").is_none());
        assert!(part(&token, 1).get("sub").is_none());
    }

    #[test]
    fn the_signature_verifies_with_the_public_key() {
        let key = test_key();
        let token = assertion(
            &key,
            None,
            &Claims {
                issuer: "a@b.example.test",
                scope: "s",
                audience: "https://oauth2.googleapis.com/token",
                subject: None,
                now: 0,
            },
        )
        .unwrap();
        let (signing_input, signature) = token.rsplit_once('.').unwrap();

        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public_key())
            .verify(
                signing_input.as_bytes(),
                &URL_SAFE_NO_PAD.decode(signature).unwrap(),
            )
            .expect("the signature verifies");
    }

    #[test]
    fn what_isnt_a_usable_key_is_refused_clearly() {
        let refused = |pem: &str| match PrivateKey::from_pem(pem) {
            Err(Error::InvalidServiceAccount(message)) => message,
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
