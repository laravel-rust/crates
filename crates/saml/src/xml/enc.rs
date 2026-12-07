//! XML Encryption of assertions and NameIDs: RSA-OAEP key transport and AES content
//! encryption.
//!
//! RSA PKCS #1 v1.5 key transport (`rsa-1_5`) is refused. Triple DES is only decrypted, as
//! pysaml2 encrypts with it, and only when CBC is allowed. Every failure that
//! depends on the key or the ciphertext reports the same `decryption_failed`, and a key that
//! doesn't decrypt is replaced by a random one so the content decryption runs either way:
//! the response doesn't tell a wrong key from a wrong padding.

use std::fmt;
use std::str::FromStr;

use aes_gcm::aead::Aead as _;
use aes_gcm::{AesGcm, KeyInit as _};
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt as _, BlockModeEncrypt as _, KeyIvInit as _};
use roxmltree::Node;

use super::{NS_DS, NS_XENC, NS_XENC11, elements, is, only_elements};
use crate::crypto::{
    Certificate, OaepDigest, PrivateKey, base64_decode, base64_encode, random_bytes,
};
use crate::error::Invalid;

const ELEMENT_TYPE: &str = "http://www.w3.org/2001/04/xmlenc#Element";
const RSA_OAEP_MGF1P: &str = "http://www.w3.org/2001/04/xmlenc#rsa-oaep-mgf1p";
const RSA_OAEP: &str = "http://www.w3.org/2009/xmlenc11#rsa-oaep";
const RSA_1_5: &str = "http://www.w3.org/2001/04/xmlenc#rsa-1_5";
const TRIPLEDES: &str = "http://www.w3.org/2001/04/xmlenc#tripledes-cbc";
const ENCRYPTED_KEY_TYPE: &str = "http://www.w3.org/2001/04/xmlenc#EncryptedKey";

/// The most encrypted keys tried for one element.
const MAX_KEYS: usize = 4;

/// A content encryption algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EncryptionAlgorithm {
    /// `http://www.w3.org/2001/04/xmlenc#aes128-cbc`.
    Aes128Cbc,
    /// `http://www.w3.org/2001/04/xmlenc#aes192-cbc`.
    Aes192Cbc,
    /// `http://www.w3.org/2001/04/xmlenc#aes256-cbc`.
    Aes256Cbc,
    /// `http://www.w3.org/2009/xmlenc11#aes128-gcm`, the default.
    Aes128Gcm,
    /// `http://www.w3.org/2009/xmlenc11#aes192-gcm`.
    Aes192Gcm,
    /// `http://www.w3.org/2009/xmlenc11#aes256-gcm`.
    Aes256Gcm,
}

impl EncryptionAlgorithm {
    const ALL: [Self; 6] = [
        Self::Aes128Cbc,
        Self::Aes192Cbc,
        Self::Aes256Cbc,
        Self::Aes128Gcm,
        Self::Aes192Gcm,
        Self::Aes256Gcm,
    ];

    /// The algorithm's URI.
    #[must_use]
    pub const fn uri(self) -> &'static str {
        match self {
            Self::Aes128Cbc => "http://www.w3.org/2001/04/xmlenc#aes128-cbc",
            Self::Aes192Cbc => "http://www.w3.org/2001/04/xmlenc#aes192-cbc",
            Self::Aes256Cbc => "http://www.w3.org/2001/04/xmlenc#aes256-cbc",
            Self::Aes128Gcm => "http://www.w3.org/2009/xmlenc11#aes128-gcm",
            Self::Aes192Gcm => "http://www.w3.org/2009/xmlenc11#aes192-gcm",
            Self::Aes256Gcm => "http://www.w3.org/2009/xmlenc11#aes256-gcm",
        }
    }

    /// The algorithm with this URI.
    #[must_use]
    pub fn from_uri(uri: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|algorithm| algorithm.uri() == uri)
    }

    /// Whether it is a CBC mode, which isn't authenticated.
    #[must_use]
    pub const fn is_cbc(self) -> bool {
        matches!(self, Self::Aes128Cbc | Self::Aes192Cbc | Self::Aes256Cbc)
    }

    const fn key_len(self) -> usize {
        match self {
            Self::Aes128Cbc | Self::Aes128Gcm => 16,
            Self::Aes192Cbc | Self::Aes192Gcm => 24,
            Self::Aes256Cbc | Self::Aes256Gcm => 32,
        }
    }
}

impl fmt::Display for EncryptionAlgorithm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.uri())
    }
}

impl FromStr for EncryptionAlgorithm {
    type Err = String;

    /// Reads the URI, or a short name such as `aes128-gcm` or `aes256-cbc`.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        Self::from_uri(value)
            .or_else(|| {
                let short = value.to_ascii_lowercase();
                Self::ALL
                    .into_iter()
                    .find(|algorithm| algorithm.uri().ends_with(&format!("#{short}")))
            })
            .ok_or_else(|| {
                format!("`{value}` isn't an encryption algorithm; use aes128-gcm, aes256-gcm, aes128-cbc or aes256-cbc")
            })
    }
}

/// The content encryption of a received element.
#[derive(Debug, Clone, Copy)]
enum Content {
    Aes(EncryptionAlgorithm),
    TripleDes,
}

impl Content {
    const fn is_cbc(self) -> bool {
        match self {
            Self::Aes(algorithm) => algorithm.is_cbc(),
            Self::TripleDes => true,
        }
    }

    const fn key_len(self) -> usize {
        match self {
            Self::Aes(algorithm) => algorithm.key_len(),
            Self::TripleDes => 24,
        }
    }
}

/// An `EncryptedKey`, read but not yet decrypted.
struct EncryptedKey {
    digest: OaepDigest,
    mgf: OaepDigest,
    label: Option<Vec<u8>>,
    cipher: Vec<u8>,
}

/// The reason for every failure that depends on the key or the plaintext: a wrong key, a wrong
/// padding, a plaintext that isn't text or isn't XML all read the same.
pub(crate) const FAILED: &str = "the encrypted element couldn't be decrypted";

/// Whether the `xenc:EncryptedData` inside `container` names a CBC algorithm.
pub(crate) fn uses_cbc(container: Node<'_, '_>) -> bool {
    elements(container)
        .find(|child| is(*child, NS_XENC, "EncryptedData"))
        .and_then(|data| elements(data).find(|child| is(*child, NS_XENC, "EncryptionMethod")))
        .and_then(|method| method.attribute("Algorithm"))
        .is_some_and(|uri| {
            uri == TRIPLEDES
                || EncryptionAlgorithm::from_uri(uri).is_some_and(EncryptionAlgorithm::is_cbc)
        })
}

/// Decrypt the `xenc:EncryptedData` inside `container` (an `EncryptedAssertion` or an
/// `EncryptedID`) with the service provider's key. Returns the plaintext XML.
pub(crate) fn decrypt(
    container: Node<'_, '_>,
    key: &PrivateKey,
    allow_cbc: bool,
) -> Result<String, Invalid> {
    let structure = |reason: &str| Invalid::new("decryption_failed", reason.to_owned());

    only_elements(container)?;
    let mut encrypted_data = None;
    let mut siblings = Vec::new();
    for child in elements(container) {
        if is(child, NS_XENC, "EncryptedData") && encrypted_data.is_none() {
            encrypted_data = Some(child);
        } else if is(child, NS_XENC, "EncryptedKey") {
            siblings.push(child);
        } else {
            return Err(structure(&format!(
                "<{}> holds an unexpected <{}>",
                container.tag_name().name(),
                child.tag_name().name()
            )));
        }
    }
    let data = encrypted_data.ok_or_else(|| structure("there is no EncryptedData"))?;

    if let Some(kind) = data.attribute("Type")
        && kind != ELEMENT_TYPE
    {
        return Err(structure("the EncryptedData doesn't hold an element"));
    }

    only_elements(data)?;
    let mut method = None;
    let mut key_info = None;
    let mut cipher_data = None;
    for child in elements(data) {
        match child.tag_name().name() {
            "EncryptionMethod" if is(child, NS_XENC, "EncryptionMethod") && method.is_none() => {
                method = Some(child)
            }
            "KeyInfo" if is(child, NS_DS, "KeyInfo") && key_info.is_none() => {
                key_info = Some(child)
            }
            "CipherData" if is(child, NS_XENC, "CipherData") && cipher_data.is_none() => {
                cipher_data = Some(child)
            }
            other => {
                return Err(structure(&format!(
                    "the EncryptedData holds an unexpected <{other}>"
                )));
            }
        }
    }

    let uri = method
        .and_then(|method| method.attribute("Algorithm"))
        .ok_or_else(|| structure("the EncryptedData has no EncryptionMethod"))?;
    let algorithm = match EncryptionAlgorithm::from_uri(uri) {
        Some(algorithm) => Content::Aes(algorithm),
        None if uri == TRIPLEDES => Content::TripleDes,
        None => {
            return Err(Invalid::new(
                "encryption_algorithm_not_allowed",
                format!("the encryption algorithm `{uri}` isn't supported"),
            ));
        }
    };
    if algorithm.is_cbc() && !allow_cbc {
        return Err(Invalid::new(
            "encryption_algorithm_not_allowed",
            format!("the message is encrypted with `{uri}`, and CBC isn't allowed"),
        ));
    }
    let content =
        cipher_value(cipher_data.ok_or_else(|| structure("the EncryptedData has no CipherData"))?)?;

    // The encrypted keys: inside KeyInfo, referenced from it, or next to the EncryptedData.
    let mut key_nodes = Vec::new();
    if let Some(key_info) = key_info {
        for child in elements(key_info) {
            if is(child, NS_XENC, "EncryptedKey") {
                key_nodes.push(child);
            } else if is(child, NS_DS, "RetrievalMethod") {
                if child.attribute("Type") != Some(ENCRYPTED_KEY_TYPE) {
                    return Err(structure(
                        "the KeyInfo has a RetrievalMethod that isn't for an EncryptedKey",
                    ));
                }
                let id = child
                    .attribute("URI")
                    .and_then(|uri| uri.strip_prefix('#'))
                    .ok_or_else(|| {
                        structure("the RetrievalMethod doesn't reference an element of the message")
                    })?;
                let target = siblings
                    .iter()
                    .find(|sibling| sibling.attribute("Id") == Some(id))
                    .ok_or_else(|| {
                        structure("the RetrievalMethod references no EncryptedKey next to the data")
                    })?;
                key_nodes.push(*target);
            }
        }
    }
    if key_nodes.is_empty() {
        key_nodes.clone_from(&siblings);
    }
    if key_nodes.is_empty() {
        return Err(structure("there is no EncryptedKey"));
    }
    if key_nodes.len() > MAX_KEYS {
        return Err(structure("there are too many EncryptedKeys"));
    }
    let keys = key_nodes
        .into_iter()
        .map(encrypted_key)
        .collect::<Result<Vec<_>, _>>()?;

    let content_key = keys
        .iter()
        .find_map(|encrypted| {
            key.decrypt_oaep(
                encrypted.digest,
                encrypted.mgf,
                encrypted.label.clone(),
                &encrypted.cipher,
            )
            .filter(|decrypted| decrypted.len() == algorithm.key_len())
        })
        .unwrap_or_else(|| random_bytes(algorithm.key_len()));

    let plaintext = decrypt_content(algorithm, &content_key, &content)
        .ok_or_else(|| Invalid::new("decryption_failed", FAILED))?;
    String::from_utf8(plaintext).map_err(|_| Invalid::new("decryption_failed", FAILED))
}

fn cipher_value(cipher_data: Node<'_, '_>) -> Result<Vec<u8>, Invalid> {
    only_elements(cipher_data)?;
    let mut values = elements(cipher_data);
    let value = values
        .next()
        .filter(|value| is(*value, NS_XENC, "CipherValue"));
    if values.next().is_some() || value.is_none() {
        return Err(Invalid::new(
            "decryption_failed",
            "the CipherData must hold one CipherValue (CipherReference isn't supported)",
        ));
    }
    value
        .and_then(|value| super::text(value).ok())
        .and_then(|text| base64_decode(&text))
        .ok_or_else(|| Invalid::new("decryption_failed", "the CipherValue isn't base64"))
}

fn encrypted_key(node: Node<'_, '_>) -> Result<EncryptedKey, Invalid> {
    let structure = |reason: &str| Invalid::new("decryption_failed", reason.to_owned());

    only_elements(node)?;
    let mut method = None;
    let mut cipher_data = None;
    for child in elements(node) {
        match child.tag_name().name() {
            "EncryptionMethod" if is(child, NS_XENC, "EncryptionMethod") && method.is_none() => {
                method = Some(child)
            }
            "CipherData" if is(child, NS_XENC, "CipherData") && cipher_data.is_none() => {
                cipher_data = Some(child)
            }
            // The key is always the service provider's own, so KeyInfo and the rest are ignored.
            "KeyInfo" | "ReferenceList" | "CarriedKeyName" => {}
            other => {
                return Err(structure(&format!(
                    "the EncryptedKey holds an unexpected <{other}>"
                )));
            }
        }
    }
    let method = method.ok_or_else(|| structure("the EncryptedKey has no EncryptionMethod"))?;
    let algorithm = method.attribute("Algorithm").unwrap_or_default();

    let (mut digest, mut mgf, mut label) = (OaepDigest::Sha1, OaepDigest::Sha1, None);
    match algorithm {
        RSA_OAEP_MGF1P | RSA_OAEP => {
            for parameter in elements(method) {
                if is(parameter, NS_DS, "DigestMethod") {
                    digest = parameter
                        .attribute("Algorithm")
                        .and_then(OaepDigest::from_digest_uri)
                        .ok_or_else(|| structure("the key transport's digest isn't supported"))?;
                } else if is(parameter, NS_XENC11, "MGF") && algorithm == RSA_OAEP {
                    mgf = parameter
                        .attribute("Algorithm")
                        .and_then(OaepDigest::from_mgf_uri)
                        .ok_or_else(|| {
                            structure(
                                "the key transport's mask generation function isn't supported",
                            )
                        })?;
                } else if is(parameter, NS_XENC, "OAEPparams") {
                    let text = super::text(parameter)?;
                    label = Some(
                        base64_decode(&text).ok_or_else(|| structure("OAEPparams isn't base64"))?,
                    );
                } else {
                    return Err(structure("the key transport has an unexpected parameter"));
                }
            }
        }
        RSA_1_5 => {
            return Err(Invalid::new(
                "encryption_algorithm_not_allowed",
                "the key is encrypted with RSA PKCS #1 v1.5 (rsa-1_5), which is refused; use RSA-OAEP",
            ));
        }
        other => {
            return Err(Invalid::new(
                "encryption_algorithm_not_allowed",
                format!("the key transport `{other}` isn't supported"),
            ));
        }
    }

    let cipher =
        cipher_value(cipher_data.ok_or_else(|| structure("the EncryptedKey has no CipherData"))?)?;
    Ok(EncryptedKey {
        digest,
        mgf,
        label,
        cipher,
    })
}

fn decrypt_content(algorithm: Content, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::consts::U12;

    let algorithm = match algorithm {
        Content::Aes(algorithm) => algorithm,
        Content::TripleDes => return decrypt_cbc::<des::TdesEde3>(key, data, 8),
    };

    macro_rules! gcm {
        ($aes:ty) => {{
            if data.len() < 12 + 16 {
                return None;
            }
            let cipher = AesGcm::<$aes, U12>::new_from_slice(key).ok()?;
            let nonce = aes_gcm::Nonce::<U12>::try_from(&data[..12]).ok()?;
            cipher.decrypt(&nonce, &data[12..]).ok()
        }};
    }
    match algorithm {
        EncryptionAlgorithm::Aes128Gcm => gcm!(aes::Aes128),
        EncryptionAlgorithm::Aes192Gcm => gcm!(aes::Aes192),
        EncryptionAlgorithm::Aes256Gcm => gcm!(aes::Aes256),
        EncryptionAlgorithm::Aes128Cbc => decrypt_cbc::<aes::Aes128>(key, data, 16),
        EncryptionAlgorithm::Aes192Cbc => decrypt_cbc::<aes::Aes192>(key, data, 16),
        EncryptionAlgorithm::Aes256Cbc => decrypt_cbc::<aes::Aes256>(key, data, 16),
    }
}

/// CBC with XML Encryption's padding, where the last byte counts the padding bytes, whatever
/// they are. The IV is the first block.
fn decrypt_cbc<C>(key: &[u8], data: &[u8], block: usize) -> Option<Vec<u8>>
where
    C: cbc::cipher::BlockCipherDecrypt + cbc::cipher::KeyInit,
{
    if data.len() < 2 * block || !data.len().is_multiple_of(block) {
        return None;
    }
    let decryptor = cbc::Decryptor::<C>::new_from_slices(key, &data[..block]).ok()?;
    let mut plaintext = decryptor
        .decrypt_padded_vec::<NoPadding>(&data[block..])
        .ok()?;
    let pad = usize::from(*plaintext.last()?);
    if pad == 0 || pad > block || pad > plaintext.len() {
        return None;
    }
    plaintext.truncate(plaintext.len() - pad);
    Some(plaintext)
}

fn encrypt_content(algorithm: EncryptionAlgorithm, key: &[u8], plaintext: &[u8]) -> Vec<u8> {
    use aes_gcm::aead::consts::U12;

    macro_rules! gcm {
        ($aes:ty) => {{
            let iv = random_bytes(12);
            let cipher =
                AesGcm::<$aes, U12>::new_from_slice(key).expect("the key has the right length");
            let nonce =
                aes_gcm::Nonce::<U12>::try_from(iv.as_slice()).expect("the IV has 12 bytes");
            let mut data = iv;
            data.extend(cipher.encrypt(&nonce, plaintext).expect("AES-GCM encrypts"));
            data
        }};
    }
    macro_rules! cbc {
        ($aes:ty) => {{
            let iv = random_bytes(16);
            let pad = 16 - plaintext.len() % 16;
            let mut padded = plaintext.to_vec();
            padded.extend(random_bytes(pad - 1));
            padded.push(u8::try_from(pad).expect("16 at most"));
            let encryptor = cbc::Encryptor::<$aes>::new_from_slices(key, &iv)
                .expect("the key has the right length");
            let mut data = iv;
            data.extend(encryptor.encrypt_padded_vec::<NoPadding>(&padded));
            data
        }};
    }

    match algorithm {
        EncryptionAlgorithm::Aes128Gcm => gcm!(aes::Aes128),
        EncryptionAlgorithm::Aes192Gcm => gcm!(aes::Aes192),
        EncryptionAlgorithm::Aes256Gcm => gcm!(aes::Aes256),
        EncryptionAlgorithm::Aes128Cbc => cbc!(aes::Aes128),
        EncryptionAlgorithm::Aes192Cbc => cbc!(aes::Aes192),
        EncryptionAlgorithm::Aes256Cbc => cbc!(aes::Aes256),
    }
}

/// Encrypt an XML element for the holder of `certificate`: an `xenc:EncryptedData` with the
/// key in an inline `xenc:EncryptedKey` (RSA-OAEP, SHA-1).
pub(crate) fn encrypt(
    plaintext: &str,
    certificate: &Certificate,
    algorithm: EncryptionAlgorithm,
) -> Result<String, String> {
    let key = random_bytes(algorithm.key_len());
    let content = encrypt_content(algorithm, &key, plaintext.as_bytes());
    let encrypted_key = certificate.encrypt_oaep(&key)?;

    Ok(format!(
        concat!(
            "<xenc:EncryptedData xmlns:xenc=\"http://www.w3.org/2001/04/xmlenc#\" ",
            "xmlns:dsig=\"http://www.w3.org/2000/09/xmldsig#\" Type=\"{element}\">",
            "<xenc:EncryptionMethod Algorithm=\"{algorithm}\"/>",
            "<dsig:KeyInfo>",
            "<xenc:EncryptedKey>",
            "<xenc:EncryptionMethod Algorithm=\"{transport}\">",
            "<dsig:DigestMethod Algorithm=\"http://www.w3.org/2000/09/xmldsig#sha1\"/>",
            "</xenc:EncryptionMethod>",
            "<xenc:CipherData><xenc:CipherValue>{key}</xenc:CipherValue></xenc:CipherData>",
            "</xenc:EncryptedKey>",
            "</dsig:KeyInfo>",
            "<xenc:CipherData><xenc:CipherValue>{content}</xenc:CipherValue></xenc:CipherData>",
            "</xenc:EncryptedData>"
        ),
        element = ELEMENT_TYPE,
        algorithm = algorithm.uri(),
        transport = RSA_OAEP_MGF1P,
        key = base64_encode(&encrypted_key),
        content = base64_encode(&content),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    fn read(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/keys/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn certificate() -> Certificate {
        Certificate::parse_all(&read("sp.crt")).unwrap().remove(0)
    }

    fn key(name: &str) -> PrivateKey {
        PrivateKey::parse(&read(name)).unwrap()
    }

    /// Decrypt `inside` an `EncryptedAssertion`, as a response holds it.
    fn open(inside: &str, key: &PrivateKey, allow_cbc: bool) -> Result<String, Invalid> {
        let xml = format!(
            "<saml:EncryptedAssertion xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\">{inside}</saml:EncryptedAssertion>"
        );
        let document = parse(&xml).unwrap();
        decrypt(document.root_element(), key, allow_cbc)
    }

    const PLAINTEXT: &str = "<saml:Assertion ID=\"_a\">été</saml:Assertion>";

    #[test]
    fn every_algorithm_round_trips() {
        for algorithm in [
            EncryptionAlgorithm::Aes128Cbc,
            EncryptionAlgorithm::Aes192Cbc,
            EncryptionAlgorithm::Aes256Cbc,
            EncryptionAlgorithm::Aes128Gcm,
            EncryptionAlgorithm::Aes192Gcm,
            EncryptionAlgorithm::Aes256Gcm,
        ] {
            let encrypted = encrypt(PLAINTEXT, &certificate(), algorithm).unwrap();
            assert_eq!(
                open(&encrypted, &key("sp.key"), true).unwrap(),
                PLAINTEXT,
                "{algorithm:?}"
            );
            // The PKCS #1 form of the same key works too.
            assert_eq!(
                open(&encrypted, &key("sp-pkcs1.key"), true).unwrap(),
                PLAINTEXT,
                "{algorithm:?}"
            );
            let refused = open(&encrypted, &key("sp.key"), false);
            if algorithm.is_cbc() {
                assert_eq!(
                    refused.unwrap_err().code,
                    "encryption_algorithm_not_allowed"
                );
            } else {
                assert_eq!(refused.unwrap(), PLAINTEXT);
            }
        }
    }

    #[test]
    fn a_wrong_key_and_a_changed_ciphertext_read_the_same() {
        for algorithm in [
            EncryptionAlgorithm::Aes128Cbc,
            EncryptionAlgorithm::Aes256Gcm,
        ] {
            let encrypted = encrypt(PLAINTEXT, &certificate(), algorithm).unwrap();
            let wrong_key = open(&encrypted, &key("sp-next.key"), true).unwrap_err();
            assert_eq!(
                (wrong_key.code, wrong_key.reason.as_str()),
                ("decryption_failed", FAILED)
            );

            // The last CipherValue is the content's.
            let start = encrypted.rfind("<xenc:CipherValue>").unwrap() + "<xenc:CipherValue>".len();
            let mut bytes = encrypted.into_bytes();
            bytes[start + 30] = if bytes[start + 30] == b'A' {
                b'B'
            } else {
                b'A'
            };
            let changed =
                open(&String::from_utf8(bytes).unwrap(), &key("sp.key"), true).unwrap_err();
            assert_eq!(
                (changed.code, changed.reason.as_str()),
                ("decryption_failed", FAILED),
                "{algorithm:?}"
            );
        }
    }

    #[test]
    fn the_key_may_sit_next_to_the_data() {
        // As Shibboleth and AD FS can send it: the EncryptedKey after the EncryptedData,
        // referenced by a RetrievalMethod, or only next to it.
        let encrypted = encrypt(PLAINTEXT, &certificate(), EncryptionAlgorithm::Aes128Gcm).unwrap();
        let start = encrypted.find("<xenc:EncryptedKey>").unwrap();
        let end = encrypted.find("</xenc:EncryptedKey>").unwrap() + "</xenc:EncryptedKey>".len();
        let encrypted_key = encrypted[start..end].replacen(
            "<xenc:EncryptedKey>",
            "<xenc:EncryptedKey xmlns:xenc=\"http://www.w3.org/2001/04/xmlenc#\" xmlns:dsig=\"http://www.w3.org/2000/09/xmldsig#\" Id=\"_k1\">",
            1,
        );
        let retrieval = "<dsig:RetrievalMethod Type=\"http://www.w3.org/2001/04/xmlenc#EncryptedKey\" URI=\"#_k1\"/>";
        let referenced = format!(
            "{}{retrieval}{}{encrypted_key}",
            &encrypted[..start],
            &encrypted[end..]
        );
        assert_eq!(open(&referenced, &key("sp.key"), true).unwrap(), PLAINTEXT);

        let without_key_info = format!(
            "{}{}{encrypted_key}",
            &encrypted[..encrypted.find("<dsig:KeyInfo>").unwrap()],
            &encrypted[encrypted.find("</dsig:KeyInfo>").unwrap() + "</dsig:KeyInfo>".len()..]
        );
        assert_eq!(
            open(&without_key_info, &key("sp.key"), true).unwrap(),
            PLAINTEXT
        );

        // A reference to something else isn't followed.
        let elsewhere = referenced.replacen("URI=\"#_k1\"", "URI=\"http://evil.example/key\"", 1);
        assert_eq!(
            open(&elsewhere, &key("sp.key"), true).unwrap_err().code,
            "decryption_failed"
        );
    }

    #[test]
    fn rsa_1_5_key_transport_is_refused() {
        let encrypted = encrypt(PLAINTEXT, &certificate(), EncryptionAlgorithm::Aes128Gcm)
            .unwrap()
            .replacen(
                RSA_OAEP_MGF1P,
                "http://www.w3.org/2001/04/xmlenc#rsa-1_5",
                1,
            );
        assert_eq!(
            open(&encrypted, &key("sp.key"), true).unwrap_err().code,
            "encryption_algorithm_not_allowed"
        );
    }

    #[test]
    fn uses_cbc_reads_the_algorithm() {
        for (algorithm, cbc) in [
            (EncryptionAlgorithm::Aes256Cbc, true),
            (EncryptionAlgorithm::Aes128Gcm, false),
        ] {
            let xml = format!(
                "<saml:EncryptedID xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\">{}</saml:EncryptedID>",
                encrypt("<saml:NameID>x</saml:NameID>", &certificate(), algorithm).unwrap()
            );
            assert_eq!(uses_cbc(parse(&xml).unwrap().root_element()), cbc);
        }
    }
}
