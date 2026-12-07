//! Cookie values as Laravel's `EncryptCookies` middleware writes and reads them.
//!
//! The middleware encrypts `hex(HMAC-SHA1(key, name + "v2")) + "|" + value` with the
//! application's key, so a value can't be moved to another cookie, and percent-encodes the
//! result for the `Set-Cookie` header.

use hmac::{Hmac, KeyInit, Mac};
use laravel::crypt::Encrypter;
use sha1::Sha1;

use crate::error::{Error, Result};

/// The prefix that binds a value to the cookie `name`.
fn prefix(name: &str, key: &[u8]) -> String {
    let Ok(mut mac) = <Hmac<Sha1> as KeyInit>::new_from_slice(key) else {
        return String::new();
    };
    mac.update(name.as_bytes());
    mac.update(b"v2");

    format!("{}|", hex::encode(mac.finalize().into_bytes()))
}

/// The value a browser holds for the cookie `name`, percent-decoded.
pub(crate) fn decode(name: &str, value: &str) -> String {
    cookie::Cookie::parse_encoded(format!("{name}={value}"))
        .map_or_else(|_| value.to_owned(), |cookie| cookie.value().to_owned())
}

/// `value` percent-encoded as `Set-Cookie` sends it.
fn encode(name: &str, value: &str) -> String {
    let encoded = cookie::Cookie::new(name, value).encoded().to_string();
    encoded
        .split_once('=')
        .map_or(encoded.clone(), |(_, value)| value.to_owned())
}

/// The plain text of the encrypted cookie `name`, or `None` when the value isn't one the
/// application encrypted for that cookie.
pub(crate) fn decrypt(encrypter: &Encrypter, name: &str, value: &str) -> Option<String> {
    let decrypted = encrypter.decrypt_string(&decode(name, value)).ok()?;

    encrypter
        .keys()
        .find_map(|key| decrypted.strip_prefix(prefix(name, key).as_str()))
        .map(str::to_owned)
}

/// `value` encrypted for the cookie `name`, as the browser should hold it.
pub(crate) fn encrypt(encrypter: &Encrypter, name: &str, value: &str) -> Result<String> {
    let ciphertext = encrypter
        .encrypt_string(&format!("{}{value}", prefix(name, encrypter.key())))
        .map_err(|error| {
            Error::failed(format!(
                "The cookie [{name}] couldn't be encrypted: {error}."
            ))
        })?;

    Ok(encode(name, &ciphertext))
}

#[cfg(test)]
mod tests {
    use laravel::crypt::Cipher;

    use super::*;

    fn encrypter() -> Encrypter {
        Encrypter::new([7; 32], Cipher::Aes256Cbc).unwrap()
    }

    #[test]
    fn encrypted_values_come_back() {
        let encrypter = encrypter();
        let value = encrypt(&encrypter, "theme", "dark").unwrap();

        assert_ne!(value, "dark");
        assert_eq!(
            decrypt(&encrypter, "theme", &value).as_deref(),
            Some("dark")
        );
    }

    #[test]
    fn a_value_is_bound_to_its_cookie() {
        let encrypter = encrypter();
        let value = encrypt(&encrypter, "theme", "dark").unwrap();

        assert_eq!(decrypt(&encrypter, "layout", &value), None);
        assert_eq!(decrypt(&encrypter, "theme", "not encrypted"), None);
    }

    #[test]
    fn values_are_percent_decoded() {
        assert_eq!(decode("name", "a%20b%3Bc"), "a b;c");
        assert_eq!(decode("name", "plain"), "plain");
    }
}
