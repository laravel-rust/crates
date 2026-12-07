//! Addresses from the headers of a message.

use std::fmt;

use serde::Serialize;

/// One address from a `From`, `To`, `Cc`, `Bcc`, `Reply-To` or `Sender` header: the PHP
/// package's `Address`.
///
/// ```
/// use laravel_imap_client::Address;
///
/// let address = Address::new(Some("Jane Doe"), "jane@example.com");
///
/// assert_eq!(address.mailbox, "jane");
/// assert_eq!(address.host, "example.com");
/// assert_eq!(address.to_string(), "Jane Doe <jane@example.com>");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
pub struct Address {
    /// The display name, decoded: `Jane Doe`. Empty when there is none.
    pub personal: String,
    /// The part before the `@`: `jane`.
    pub mailbox: String,
    /// The part after the `@`: `example.com`.
    pub host: String,
    /// The address: `jane@example.com`.
    pub mail: String,
    /// The name and the address: `Jane Doe <jane@example.com>`, or the address alone.
    pub full: String,
}

impl Address {
    /// An address with an optional display name.
    #[must_use]
    pub fn new(personal: Option<&str>, mail: &str) -> Self {
        let personal = personal.unwrap_or_default().trim().to_owned();
        let mail = mail.trim().to_owned();
        let (mailbox, host) = match mail.rsplit_once('@') {
            Some((mailbox, host)) => (mailbox.to_owned(), host.to_owned()),
            None => (mail.clone(), String::new()),
        };
        let full = if personal.is_empty() {
            mail.clone()
        } else if mail.is_empty() {
            personal.clone()
        } else {
            format!("{personal} <{mail}>")
        };

        Self {
            personal,
            mailbox,
            host,
            mail,
            full,
        }
    }
}

impl fmt::Display for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_without_a_name_is_just_the_address() {
        let address = Address::new(None, "jane@example.com");

        assert_eq!(address.personal, "");
        assert_eq!(address.full, "jane@example.com");
        assert_eq!(address.to_string(), "jane@example.com");
    }

    #[test]
    fn an_address_without_a_host_keeps_its_mailbox() {
        let address = Address::new(Some("Postmaster"), "postmaster");

        assert_eq!(address.mailbox, "postmaster");
        assert_eq!(address.host, "");
        assert_eq!(address.full, "Postmaster <postmaster>");
    }
}
