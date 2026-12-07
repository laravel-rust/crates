//! Keys, certificates, digests and the signature and key transport algorithms.

use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use rsa::pkcs1::{DecodeRsaPrivateKey as _, DecodeRsaPublicKey as _};
use rsa::pkcs8::DecodePrivateKey as _;
use rsa::traits::PublicKeyParts as _;
use rsa::{Oaep, Pkcs1v15Sign, PrivateKey as RsaPrivateKey, PublicKey as RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest as _, Sha224, Sha256, Sha384, Sha512};

/// The smallest RSA key accepted, in bits.
pub(crate) const MIN_RSA_BITS: usize = 2048;

/// Base64 that accepts padding or none, for values read from messages.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Decode base64, ignoring the whitespace that XML and PEM put in it.
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    LENIENT.decode(compact).ok()
}

/// Encode base64 on one line.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Compare two byte strings in time that depends only on their lengths.
pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// A signature algorithm for messages, metadata and HTTP-Redirect query strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignatureAlgorithm {
    /// `http://www.w3.org/2000/09/xmldsig#rsa-sha1`. Refused unless SHA-1 is allowed.
    RsaSha1,
    /// `http://www.w3.org/2001/04/xmldsig-more#rsa-sha256`, the default.
    RsaSha256,
    /// `http://www.w3.org/2001/04/xmldsig-more#rsa-sha384`.
    RsaSha384,
    /// `http://www.w3.org/2001/04/xmldsig-more#rsa-sha512`.
    RsaSha512,
}

impl SignatureAlgorithm {
    /// The algorithm's URI.
    #[must_use]
    pub const fn uri(self) -> &'static str {
        match self {
            Self::RsaSha1 => "http://www.w3.org/2000/09/xmldsig#rsa-sha1",
            Self::RsaSha256 => "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256",
            Self::RsaSha384 => "http://www.w3.org/2001/04/xmldsig-more#rsa-sha384",
            Self::RsaSha512 => "http://www.w3.org/2001/04/xmldsig-more#rsa-sha512",
        }
    }

    /// The algorithm with this URI.
    #[must_use]
    pub fn from_uri(uri: &str) -> Option<Self> {
        [
            Self::RsaSha1,
            Self::RsaSha256,
            Self::RsaSha384,
            Self::RsaSha512,
        ]
        .into_iter()
        .find(|algorithm| algorithm.uri() == uri)
    }

    /// Whether it hashes with SHA-1.
    #[must_use]
    pub const fn is_sha1(self) -> bool {
        matches!(self, Self::RsaSha1)
    }

    const fn digest(self) -> DigestAlgorithm {
        match self {
            Self::RsaSha1 => DigestAlgorithm::Sha1,
            Self::RsaSha256 => DigestAlgorithm::Sha256,
            Self::RsaSha384 => DigestAlgorithm::Sha384,
            Self::RsaSha512 => DigestAlgorithm::Sha512,
        }
    }
}

impl fmt::Display for SignatureAlgorithm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.uri())
    }
}

impl FromStr for SignatureAlgorithm {
    type Err = String;

    /// Reads the URI, or a short name: `rsa-sha256` (or `sha256`), `rsa-sha384`, `rsa-sha512`,
    /// `rsa-sha1`.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        if let Some(algorithm) = Self::from_uri(value) {
            return Ok(algorithm);
        }
        match value.to_ascii_lowercase().trim_start_matches("rsa-") {
            "sha1" => Ok(Self::RsaSha1),
            "sha256" => Ok(Self::RsaSha256),
            "sha384" => Ok(Self::RsaSha384),
            "sha512" => Ok(Self::RsaSha512),
            _ => Err(format!(
                "`{value}` isn't a signature algorithm; use rsa-sha256, rsa-sha384, rsa-sha512 or rsa-sha1"
            )),
        }
    }
}

/// A digest algorithm for signature references and certificate fingerprints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DigestAlgorithm {
    /// `http://www.w3.org/2000/09/xmldsig#sha1`. Refused unless SHA-1 is allowed.
    Sha1,
    /// `http://www.w3.org/2001/04/xmlenc#sha256`, the default.
    Sha256,
    /// `http://www.w3.org/2001/04/xmldsig-more#sha384`.
    Sha384,
    /// `http://www.w3.org/2001/04/xmlenc#sha512`.
    Sha512,
}

impl DigestAlgorithm {
    /// The algorithm's URI.
    #[must_use]
    pub const fn uri(self) -> &'static str {
        match self {
            Self::Sha1 => "http://www.w3.org/2000/09/xmldsig#sha1",
            Self::Sha256 => "http://www.w3.org/2001/04/xmlenc#sha256",
            Self::Sha384 => "http://www.w3.org/2001/04/xmldsig-more#sha384",
            Self::Sha512 => "http://www.w3.org/2001/04/xmlenc#sha512",
        }
    }

    /// The algorithm with this URI.
    #[must_use]
    pub fn from_uri(uri: &str) -> Option<Self> {
        [Self::Sha1, Self::Sha256, Self::Sha384, Self::Sha512]
            .into_iter()
            .find(|algorithm| algorithm.uri() == uri)
    }

    /// Whether it is SHA-1.
    #[must_use]
    pub const fn is_sha1(self) -> bool {
        matches!(self, Self::Sha1)
    }

    /// The length of its digests, in bytes.
    pub(crate) const fn len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    /// The digest of `data`.
    pub(crate) fn digest(self, data: &[u8]) -> Vec<u8> {
        let mut hasher = self.hasher();
        hasher.update(data);
        hasher.finish()
    }

    /// A digest to feed piece by piece.
    pub(crate) fn hasher(self) -> Hasher {
        match self {
            Self::Sha1 => Hasher::Sha1(Sha1::new()),
            Self::Sha256 => Hasher::Sha256(Sha256::new()),
            Self::Sha384 => Hasher::Sha384(Sha384::new()),
            Self::Sha512 => Hasher::Sha512(Sha512::new()),
        }
    }
}

/// A digest being computed, fed piece by piece.
pub(crate) enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
    Sha384(Sha384),
    Sha512(Sha512),
}

impl Hasher {
    pub(crate) fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(hasher) => hasher.update(data),
            Self::Sha256(hasher) => hasher.update(data),
            Self::Sha384(hasher) => hasher.update(data),
            Self::Sha512(hasher) => hasher.update(data),
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        match self {
            Self::Sha1(hasher) => hasher.finalize().to_vec(),
            Self::Sha256(hasher) => hasher.finalize().to_vec(),
            Self::Sha384(hasher) => hasher.finalize().to_vec(),
            Self::Sha512(hasher) => hasher.finalize().to_vec(),
        }
    }
}

impl fmt::Display for DigestAlgorithm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.uri())
    }
}

impl FromStr for DigestAlgorithm {
    type Err = String;

    /// Reads the URI, or a short name: `sha256`, `sha384`, `sha512`, `sha1`.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        if let Some(algorithm) = Self::from_uri(value) {
            return Ok(algorithm);
        }
        match value.to_ascii_lowercase().replace('-', "").as_str() {
            "sha1" => Ok(Self::Sha1),
            "sha256" => Ok(Self::Sha256),
            "sha384" => Ok(Self::Sha384),
            "sha512" => Ok(Self::Sha512),
            _ => Err(format!(
                "`{value}` isn't a digest algorithm; use sha256, sha384, sha512 or sha1"
            )),
        }
    }
}

/// The digests that RSA-OAEP key transport may name, SHA-224 included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OaepDigest {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

impl OaepDigest {
    pub(crate) fn from_digest_uri(uri: &str) -> Option<Self> {
        match uri {
            "http://www.w3.org/2000/09/xmldsig#sha1" => Some(Self::Sha1),
            "http://www.w3.org/2001/04/xmldsig-more#sha224" => Some(Self::Sha224),
            "http://www.w3.org/2001/04/xmlenc#sha256" => Some(Self::Sha256),
            "http://www.w3.org/2001/04/xmldsig-more#sha384" => Some(Self::Sha384),
            "http://www.w3.org/2001/04/xmlenc#sha512" => Some(Self::Sha512),
            _ => None,
        }
    }

    pub(crate) fn from_mgf_uri(uri: &str) -> Option<Self> {
        match uri {
            "http://www.w3.org/2009/xmlenc11#mgf1sha1" => Some(Self::Sha1),
            "http://www.w3.org/2009/xmlenc11#mgf1sha224" => Some(Self::Sha224),
            "http://www.w3.org/2009/xmlenc11#mgf1sha256" => Some(Self::Sha256),
            "http://www.w3.org/2009/xmlenc11#mgf1sha384" => Some(Self::Sha384),
            "http://www.w3.org/2009/xmlenc11#mgf1sha512" => Some(Self::Sha512),
            _ => None,
        }
    }
}

/// Read PEM blocks of one kind, or a bare base64 body as PHP settings hold it.
fn pem_blocks(text: &str, label: &str) -> Result<Vec<Vec<u8>>, String> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");

    if !text.contains("-----BEGIN") {
        return base64_decode(text)
            .filter(|der| !der.is_empty())
            .map(|der| vec![der])
            .ok_or_else(|| format!("the {} isn't PEM or base64", label.to_lowercase()));
    }

    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(&begin) {
        let body_start = start + begin.len();
        let Some(length) = rest[body_start..].find(&end) else {
            return Err(format!("a {} block has no END line", label.to_lowercase()));
        };
        let body = &rest[body_start..body_start + length];
        let der = base64_decode(body)
            .ok_or_else(|| format!("a {} block isn't valid base64", label.to_lowercase()))?;
        blocks.push(der);
        rest = &rest[body_start + length + end.len()..];
    }
    Ok(blocks)
}

/// An X.509 certificate with an RSA key.
#[derive(Clone, PartialEq, Eq)]
pub struct Certificate {
    der: Vec<u8>,
    /// The `RSAPublicKey` (PKCS #1) DER of its key.
    public_key: Vec<u8>,
    bits: usize,
}

impl fmt::Debug for Certificate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Certificate")
            .field("sha256", &hex(&DigestAlgorithm::Sha256.digest(&self.der)))
            .field("bits", &self.bits)
            .finish()
    }
}

impl Certificate {
    /// Read every certificate in `text`: PEM blocks, or one base64 body without the
    /// `BEGIN CERTIFICATE` lines, as PHP settings hold it.
    ///
    /// # Errors
    ///
    /// Fails when the text holds no certificate, a certificate doesn't parse, or a key isn't
    /// RSA of at least 2048 bits.
    pub fn parse_all(text: &str) -> Result<Vec<Self>, String> {
        let certificates = pem_blocks(text, "CERTIFICATE")?
            .into_iter()
            .map(|der| Self::from_der(&der))
            .collect::<Result<Vec<_>, _>>()?;
        if certificates.is_empty() {
            return Err("no certificate was found".to_owned());
        }
        Ok(certificates)
    }

    /// Read one certificate from DER.
    ///
    /// # Errors
    ///
    /// Fails when it doesn't parse or its key isn't RSA of at least 2048 bits.
    pub fn from_der(der: &[u8]) -> Result<Self, String> {
        use x509_parser::prelude::{FromDer as _, X509Certificate};
        use x509_parser::public_key::PublicKey;

        let (rest, certificate) = X509Certificate::from_der(der)
            .map_err(|error| format!("the certificate doesn't parse: {error}"))?;
        if !rest.is_empty() {
            return Err("the certificate has trailing data".to_owned());
        }

        let info = certificate.public_key();
        let bits = match info.parsed() {
            Ok(PublicKey::RSA(key)) => key.key_size(),
            Ok(_) => return Err("the certificate's key isn't an RSA key".to_owned()),
            Err(error) => return Err(format!("the certificate's key doesn't parse: {error}")),
        };
        if bits < MIN_RSA_BITS {
            return Err(format!(
                "the certificate's RSA key has {bits} bits; keys under {MIN_RSA_BITS} bits are refused"
            ));
        }

        Ok(Self {
            der: der.to_vec(),
            public_key: info.subject_public_key.data.to_vec(),
            bits,
        })
    }

    /// The certificate's base64 body, as metadata and `X509Certificate` elements hold it.
    #[must_use]
    pub fn base64(&self) -> String {
        base64_encode(&self.der)
    }

    /// Whether `signature` is this certificate's key's signature of `message`.
    pub(crate) fn verify(
        &self,
        algorithm: SignatureAlgorithm,
        message: &[u8],
        signature: &[u8],
    ) -> bool {
        use ring::signature::{
            RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY, RSA_PKCS1_2048_8192_SHA256,
            RSA_PKCS1_2048_8192_SHA384, RSA_PKCS1_2048_8192_SHA512, UnparsedPublicKey,
        };

        let parameters = match algorithm {
            SignatureAlgorithm::RsaSha1 => &RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
            SignatureAlgorithm::RsaSha256 => &RSA_PKCS1_2048_8192_SHA256,
            SignatureAlgorithm::RsaSha384 => &RSA_PKCS1_2048_8192_SHA384,
            SignatureAlgorithm::RsaSha512 => &RSA_PKCS1_2048_8192_SHA512,
        };
        UnparsedPublicKey::new(parameters, &self.public_key)
            .verify(message, signature)
            .is_ok()
    }

    /// Encrypt a content key to this certificate's key with RSA-OAEP (SHA-1, MGF1 SHA-1).
    pub(crate) fn encrypt_oaep(&self, key: &[u8]) -> Result<Vec<u8>, String> {
        let public = RsaPublicKey::from_pkcs1_der(&self.public_key)
            .map_err(|error| format!("the certificate's key can't encrypt: {error}"))?;
        public
            .encrypt(&mut Random, Oaep::<Sha1>::new(), key)
            .map_err(|error| format!("RSA-OAEP encryption failed: {error}"))
    }
}

/// The service provider's RSA private key.
#[derive(Clone)]
pub struct PrivateKey {
    key: RsaPrivateKey,
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PrivateKey")
            .field("bits", &(self.key.size() * 8))
            .finish_non_exhaustive()
    }
}

impl PrivateKey {
    /// Read a PEM key, `PRIVATE KEY` (PKCS #8) or `RSA PRIVATE KEY` (PKCS #1), or a base64 body
    /// without the PEM lines.
    ///
    /// # Errors
    ///
    /// Fails when it doesn't parse, isn't RSA, or has fewer than 2048 bits.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.contains("ENCRYPTED PRIVATE KEY") {
            return Err("the private key is encrypted; give it without a passphrase".to_owned());
        }

        let der = if text.contains("-----BEGIN RSA PRIVATE KEY-----") {
            let blocks = pem_blocks(text, "RSA PRIVATE KEY")?;
            let der = blocks.into_iter().next().unwrap_or_default();
            return Self::checked(
                RsaPrivateKey::from_pkcs1_der(&der)
                    .map_err(|error| format!("the RSA private key doesn't parse: {error}"))?,
            );
        } else {
            pem_blocks(text, "PRIVATE KEY")?
                .into_iter()
                .next()
                .unwrap_or_default()
        };

        let key = RsaPrivateKey::from_pkcs8_der(&der)
            .or_else(|_| RsaPrivateKey::from_pkcs1_der(&der))
            .map_err(|error| format!("the private key doesn't parse as an RSA key: {error}"))?;
        Self::checked(key)
    }

    fn checked(key: RsaPrivateKey) -> Result<Self, String> {
        let bits = key.size() * 8;
        if bits < MIN_RSA_BITS {
            return Err(format!(
                "the private key has {bits} bits; keys under {MIN_RSA_BITS} bits are refused"
            ));
        }
        Ok(Self { key })
    }

    /// Whether the certificate holds this key's public half.
    pub(crate) fn matches(&self, certificate: &Certificate) -> bool {
        RsaPublicKey::from_pkcs1_der(&certificate.public_key)
            .is_ok_and(|public| public == self.key.to_public_key())
    }

    /// Sign `message` with RSA PKCS #1 v1.5.
    pub(crate) fn sign(
        &self,
        algorithm: SignatureAlgorithm,
        message: &[u8],
    ) -> Result<Vec<u8>, String> {
        let digest = algorithm.digest().digest(message);
        let padding = match algorithm {
            SignatureAlgorithm::RsaSha1 => Pkcs1v15Sign::new::<Sha1>(),
            SignatureAlgorithm::RsaSha256 => Pkcs1v15Sign::new::<Sha256>(),
            SignatureAlgorithm::RsaSha384 => Pkcs1v15Sign::new::<Sha384>(),
            SignatureAlgorithm::RsaSha512 => Pkcs1v15Sign::new::<Sha512>(),
        };
        self.key
            .sign(padding, &digest)
            .map_err(|error| format!("signing failed: {error}"))
    }

    /// Decrypt an RSA-OAEP encrypted key. Every failure is the same `None`.
    pub(crate) fn decrypt_oaep(
        &self,
        digest: OaepDigest,
        mgf: OaepDigest,
        label: Option<Vec<u8>>,
        ciphertext: &[u8],
    ) -> Option<Vec<u8>> {
        macro_rules! decrypt {
            ($digest:ty, $mgf:ty) => {{
                let padding = match label {
                    Some(label) => Oaep::<$digest, $mgf>::new_with_mgf_hash_and_label(label),
                    None => Oaep::<$digest, $mgf>::new_with_mgf_hash(),
                };
                self.key.decrypt(padding, ciphertext).ok()
            }};
        }
        macro_rules! with_mgf {
            ($digest:ty) => {
                match mgf {
                    OaepDigest::Sha1 => decrypt!($digest, Sha1),
                    OaepDigest::Sha224 => decrypt!($digest, Sha224),
                    OaepDigest::Sha256 => decrypt!($digest, Sha256),
                    OaepDigest::Sha384 => decrypt!($digest, Sha384),
                    OaepDigest::Sha512 => decrypt!($digest, Sha512),
                }
            };
        }

        match digest {
            OaepDigest::Sha1 => with_mgf!(Sha1),
            OaepDigest::Sha224 => with_mgf!(Sha224),
            OaepDigest::Sha256 => with_mgf!(Sha256),
            OaepDigest::Sha384 => with_mgf!(Sha384),
            OaepDigest::Sha512 => with_mgf!(Sha512),
        }
    }
}

/// Random bytes from the operating system.
pub(crate) fn random_bytes(length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    let Ok(()) = rsa::rand_core::TryRng::try_fill_bytes(&mut Random, &mut bytes);
    bytes
}

/// The operating system's random number generator, for RSA and IVs.
struct Random;

impl rsa::rand_core::TryRng for Random {
    type Error = std::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut bytes = [0u8; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut bytes = [0u8; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, destination: &mut [u8]) -> Result<(), Self::Error> {
        use ring::rand::SecureRandom as _;
        ring::rand::SystemRandom::new()
            .fill(destination)
            .expect("the operating system's random number generator failed");
        Ok(())
    }
}

impl rsa::rand_core::TryCryptoRng for Random {}

/// Lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// Read a hex fingerprint, with or without colons.
pub(crate) fn parse_fingerprint(text: &str) -> Option<Vec<u8>> {
    let digits: String = text
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-'))
        .collect();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&digits[index..index + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn algorithms_read_uris_and_short_names() {
        assert_eq!(
            "rsa-sha256".parse::<SignatureAlgorithm>().unwrap(),
            SignatureAlgorithm::RsaSha256
        );
        assert_eq!(
            "SHA512".parse::<SignatureAlgorithm>().unwrap(),
            SignatureAlgorithm::RsaSha512
        );
        assert_eq!(
            "http://www.w3.org/2000/09/xmldsig#rsa-sha1"
                .parse::<SignatureAlgorithm>()
                .unwrap(),
            SignatureAlgorithm::RsaSha1
        );
        assert!("dsa-sha1".parse::<SignatureAlgorithm>().is_err());
        assert_eq!(
            "sha-384".parse::<DigestAlgorithm>().unwrap(),
            DigestAlgorithm::Sha384
        );
        assert_eq!(
            DigestAlgorithm::from_uri("http://www.w3.org/2001/04/xmlenc#sha256"),
            Some(DigestAlgorithm::Sha256)
        );
    }

    #[test]
    fn fingerprints_read_with_or_without_colons() {
        assert_eq!(parse_fingerprint("AB:cd:01"), Some(vec![0xab, 0xcd, 0x01]));
        assert_eq!(parse_fingerprint("abcd01"), Some(vec![0xab, 0xcd, 0x01]));
        assert_eq!(parse_fingerprint("abc"), None);
        assert_eq!(hex(&[0xab, 0x01]), "ab01");
    }

    #[test]
    fn base64_ignores_whitespace() {
        assert_eq!(base64_decode("aGVs\n bG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVsbG8").unwrap(), b"hello");
        assert!(base64_decode("not base64!").is_none());
    }

    #[test]
    fn constant_time_eq_compares() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
