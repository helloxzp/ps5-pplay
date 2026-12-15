//! Who this client is to a host: a self-signed certificate and its key. The host remembers the
//! certificate when pairing and lets only it in over HTTPS afterwards.
//!
//! Moonlight uses RSA-2048; this is ECDSA P-256, which ring signs with and the hosts' OpenSSL
//! verifies through the certificate's own key type.

use std::path::Path;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};

pub struct Identity {
    cert_pem: String,
    key_pem: String,
}

impl Identity {
    /// A new certificate, valid for 20 years.
    pub fn generate() -> Result<Identity, String> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(|e| e.to_string())?;
        params.distinguished_name.push(rcgen::DnType::CommonName, "NVIDIA GameStream Client");
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2044, 1, 1);
        let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
        Ok(Identity { cert_pem: cert.pem(), key_pem: key.serialize_pem() })
    }

    /// The identity kept in `dir` (`client.pem`, `client.key`), made and kept there the first
    /// time. The key is readable by this user only.
    pub fn load_or_create(dir: &Path) -> Result<Identity, String> {
        let (cert, key) = (dir.join("client.pem"), dir.join("client.key"));
        if let (Ok(cert_pem), Ok(key_pem)) = (std::fs::read_to_string(&cert), std::fs::read_to_string(&key)) {
            let id = Identity { cert_pem, key_pem };
            id.cert_der()?;
            id.key_der()?;
            return Ok(id);
        }
        let id = Identity::generate()?;
        let failed = |e: std::io::Error| format!("could not keep the client identity: {e}");
        {
            use std::io::Write;
            #[cfg(unix)]
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            b.mode(0o700);
            b.recursive(true).create(dir).map_err(failed)?;
            let mut o = std::fs::OpenOptions::new();
            #[cfg(unix)]
            o.mode(0o600);
            o.write(true).create(true).truncate(true).open(&key).map_err(failed)?.write_all(id.key_pem.as_bytes()).map_err(failed)?;
            std::fs::write(&cert, &id.cert_pem).map_err(failed)?;
        }
        Ok(id)
    }

    pub fn cert_pem(&self) -> &str {
        &self.cert_pem
    }

    pub(crate) fn cert_der(&self) -> Result<CertificateDer<'static>, String> {
        CertificateDer::from_pem_slice(self.cert_pem.as_bytes()).map_err(|_| "the client certificate is unreadable".to_owned())
    }

    pub(crate) fn key_der(&self) -> Result<PrivatePkcs8KeyDer<'static>, String> {
        PrivatePkcs8KeyDer::from_pem_slice(self.key_pem.as_bytes()).map_err(|_| "the client key is unreadable".to_owned())
    }

    /// The id the host files this client under: 16 hex digits from the certificate, so it stays
    /// the same as long as the certificate does.
    pub fn unique_id(&self) -> String {
        let d = Sha256::digest(self.cert_pem.as_bytes());
        d[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// An ECDSA P-256 / SHA-256 signature (ASN.1 DER) of `data`.
    pub(crate) fn sign(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
        let rng = ring::rand::SystemRandom::new();
        let key = self.key_der()?;
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key.secret_pkcs8_der(), &rng)
            .map_err(|e| format!("the client key is not ECDSA P-256: {e}"))?;
        pair.sign(&rng, data).map(|s| s.as_ref().to_vec()).map_err(|_| "signing failed".to_owned())
    }
}

/// The signature value of a DER certificate: `Certificate ::= SEQUENCE { tbs, algorithm,
/// BIT STRING signature }`. Pairing hashes it in.
pub(crate) fn cert_signature(der: &[u8]) -> Option<&[u8]> {
    let (_, cert, _) = tlv(der)?;
    let (_, _, rest) = tlv(cert)?; // tbsCertificate
    let (_, _, rest) = tlv(rest)?; // signatureAlgorithm
    let (tag, bits, _) = tlv(rest)?;
    // A BIT STRING: its first byte counts unused bits, 0 for a signature.
    (tag == 0x03 && bits.first() == Some(&0)).then(|| &bits[1..])
}

/// One DER element: its tag, its content and what follows it.
fn tlv(d: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, d) = d.split_first()?;
    let (&first, mut d) = d.split_first()?;
    let len = if first < 0x80 {
        first as usize
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || d.len() < n {
            return None;
        }
        let len = d[..n].iter().fold(0usize, |a, &b| a << 8 | b as usize);
        d = &d[n..];
        len
    };
    (d.len() >= len).then(|| (tag, &d[..len], &d[len..]))
}

/// Whether `signature` is the host certificate's key's SHA-256 signature of `data` (RSA PKCS#1,
/// as Sunshine signs, or ECDSA P-256).
pub(crate) fn verify(cert_der: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let der = CertificateDer::from(cert_der);
    let Ok(cert) = webpki::EndEntityCert::try_from(&der) else { return false };
    [
        webpki::ring::RSA_PKCS1_2048_8192_SHA256,
        webpki::ring::RSA_PKCS1_2048_8192_SHA256_ABSENT_PARAMS,
        webpki::ring::ECDSA_P256_SHA256,
    ]
    .into_iter()
    .any(|alg| cert.verify_signature(alg, data, signature).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_signs_what_its_certificate_verifies_and_keeps_its_id() {
        let id = Identity::generate().unwrap();
        let der = id.cert_der().unwrap();
        let sig = id.sign(b"secret").unwrap();
        assert!(verify(&der, b"secret", &sig));
        assert!(!verify(&der, b"other", &sig));
        assert!(cert_signature(&der).is_some_and(|s| s.len() > 60));
        assert_eq!(id.unique_id().len(), 16);
        assert_ne!(id.unique_id(), Identity::generate().unwrap().unique_id());

        let dir = std::env::temp_dir().join(format!("rp-gs-identity-{}", std::process::id()));
        let kept = Identity::load_or_create(&dir).unwrap();
        assert_eq!(Identity::load_or_create(&dir).unwrap().unique_id(), kept.unique_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("client.key")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
