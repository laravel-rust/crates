use serde::{Deserialize, Serialize};

/// The device tokens a notification goes to.
///
/// A notifiable returns one from [`Receives<Apn>`](laravel::notification::Receives). A
/// token, or a list of them, converts into it:
///
/// ```
/// use laravel_apn::Devices;
///
/// let one: Devices = "00fc13adff785122b4ad28809a3420982341241421348097878e577c991de8f0".into();
/// let several: Devices = vec!["a1b2".to_owned(), "c3d4".to_owned()].into();
///
/// assert_eq!(one.len(), 1);
/// assert_eq!(several.len(), 2);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Devices(Vec<String>);

impl Devices {
    /// The devices with these tokens.
    #[must_use]
    pub fn new<I>(tokens: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        Self(tokens.into_iter().map(Into::into).collect())
    }

    /// The tokens, in the order they were given.
    #[must_use]
    pub fn tokens(&self) -> &[String] {
        &self.0
    }

    /// How many devices there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no devices.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<&str> for Devices {
    fn from(token: &str) -> Self {
        Self(vec![token.to_owned()])
    }
}

impl From<String> for Devices {
    fn from(token: String) -> Self {
        Self(vec![token])
    }
}

impl From<&String> for Devices {
    fn from(token: &String) -> Self {
        Self(vec![token.clone()])
    }
}

impl From<Vec<String>> for Devices {
    fn from(tokens: Vec<String>) -> Self {
        Self(tokens)
    }
}

impl From<Vec<&str>> for Devices {
    fn from(tokens: Vec<&str>) -> Self {
        Self::new(tokens)
    }
}

impl From<&[String]> for Devices {
    fn from(tokens: &[String]) -> Self {
        Self(tokens.to_vec())
    }
}

impl<const N: usize> From<[&str; N]> for Devices {
    fn from(tokens: [&str; N]) -> Self {
        Self::new(tokens)
    }
}

impl<S: Into<String>> FromIterator<S> for Devices {
    fn from_iter<I: IntoIterator<Item = S>>(tokens: I) -> Self {
        Self::new(tokens)
    }
}

/// Whether a token can be one APNs issued: hexadecimal digits, and at least one of them. A
/// token becomes part of a URL, so anything else is refused without asking APNs.
pub(crate) fn is_device_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_lists_of_tokens_convert() {
        let token = String::from("a1b2c3");

        assert_eq!(Devices::from("a1b2c3").tokens(), ["a1b2c3"]);
        assert_eq!(Devices::from(&token).tokens(), ["a1b2c3"]);
        assert_eq!(Devices::from(token.clone()).tokens(), ["a1b2c3"]);
        assert_eq!(Devices::from(vec![token.clone(), "d4".into()]).len(), 2);
        assert_eq!(Devices::from(vec!["a1", "b2"]).tokens(), ["a1", "b2"]);
        assert_eq!(Devices::from(["a1", "b2", "c3"]).len(), 3);
        assert_eq!(Devices::from(&[token.clone()][..]).tokens(), ["a1b2c3"]);

        let collected: Devices = ["a1", "b2"].into_iter().collect();
        assert_eq!(collected, Devices::new(["a1", "b2"]));

        assert!(Devices::default().is_empty());
        assert!(!collected.is_empty());
    }

    #[test]
    fn devices_are_stored_as_a_plain_list() {
        let devices = Devices::new(["a1", "b2"]);
        let stored = serde_json::to_string(&devices).unwrap();

        assert_eq!(stored, r#"["a1","b2"]"#);
        assert_eq!(serde_json::from_str::<Devices>(&stored).unwrap(), devices);
    }

    #[test]
    fn a_device_token_is_hexadecimal() {
        assert!(is_device_token(
            "00fc13adff785122b4ad28809a3420982341241421348097878e577c991de8f0"
        ));
        assert!(is_device_token("ABCDEF0123"));

        for token in [
            "",
            "not-a-token",
            "00fc 13ad",
            "../3/device/00",
            "00fc?x=1",
            "00fc/00",
        ] {
            assert!(!is_device_token(token), "{token:?}");
        }
    }
}
