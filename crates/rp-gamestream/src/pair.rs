//! Pairing with a PIN, sans-IO (moonlight-common-c `Pairing.c`, hosts of generation 7 on).
//!
//! The client makes up a PIN and the person types it into the host (Sunshine's web page, PIN tab).
//! Both sides then prove they know it without sending it, and each proves it holds its
//! certificate's key, so a host in the middle is found out:
//!
//! 1. `getservercert`: a salt and our certificate; the AES key is SHA-256(salt ‖ PIN)[..16]. The
//!    host answers once the PIN is typed, with its certificate.
//! 2. `clientchallenge`: 16 random bytes, AES-128-ECB.
//! 3. `serverchallengeresp`: from the host's answer (its hash and its own challenge), our hash
//!    SHA-256(its challenge ‖ our certificate's signature ‖ our secret).
//! 4. `clientpairingsecret`: the host's secret checked against its signature and its hash (a
//!    wrong PIN shows here), then our secret and our signature of it.
//! 5. `pairchallenge` over HTTPS with our certificate, the host's pinned.

use aes::Aes128;
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use sha2::{Digest, Sha256};

use crate::identity::{Identity, cert_signature, verify};
use crate::xml::tag;

/// A request to the host: its path and query, and whether over HTTPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub https: bool,
    pub path_and_query: String,
}

/// What to do after a step.
#[derive(Debug)]
pub enum Step {
    Send(Request),
    /// Paired: the host's certificate (PEM), to keep and pin from now on.
    Paired { server_cert_pem: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairError {
    /// The PIN typed into the host isn't this one.
    WrongPin,
    /// The host is pairing with someone else (or a pairing it hasn't finished).
    AlreadyInProgress,
    /// The host said no at this step (`paired` 0), as when its pairing was cancelled.
    Refused(u8),
    /// The host's signature doesn't match its certificate: someone in between.
    Impostor,
    /// An answer that isn't what this step expects, or a crypto failure here.
    Invalid(String),
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairError::WrongPin => f.write_str("the PIN entered on the host is not this one"),
            PairError::AlreadyInProgress => f.write_str("the host is already pairing; cancel that there and try again"),
            PairError::Refused(stage) => write!(f, "the host refused at step {stage}"),
            PairError::Impostor => f.write_str("the host's signature doesn't match its certificate"),
            PairError::Invalid(why) => f.write_str(why),
        }
    }
}

enum Stage {
    ServerCert,
    ServerChallenge,
    PairingSecret,
    PairChallenge,
    Done,
}

pub struct Pairing<'a> {
    id: &'a Identity,
    device_name: String,
    stage: Stage,
    aes_key: [u8; 16],
    server_cert_pem: String,
    server_cert_der: Vec<u8>,
    challenge: [u8; 16],
    server_response: [u8; 32],
    client_secret: [u8; 16],
}

impl<'a> Pairing<'a> {
    /// Starts pairing with `pin` (digits the person types into the host). Returns the first request.
    pub fn start(id: &'a Identity, pin: &str, device_name: &str) -> Result<(Pairing<'a>, Request), PairError> {
        let salt: [u8; 16] = random()?;
        let mut aes_key = [0; 16];
        aes_key.copy_from_slice(&Sha256::digest([&salt[..], pin.as_bytes()].concat())[..16]);
        let p = Pairing {
            id,
            device_name: device_name.chars().filter(char::is_ascii_alphanumeric).collect(),
            stage: Stage::ServerCert,
            aes_key,
            server_cert_pem: String::new(),
            server_cert_der: Vec::new(),
            challenge: [0; 16],
            server_response: [0; 32],
            client_secret: [0; 16],
        };
        let first = p.pair(false, &format!("phrase=getservercert&salt={}&clientcert={}", hex(&salt), hex(id.cert_pem().as_bytes())));
        Ok((p, first))
    }

    /// The host's answer to the last request. After an error, send [`Pairing::unpair`].
    pub fn next(&mut self, body: &str) -> Result<Step, PairError> {
        let stage = match self.stage {
            Stage::ServerCert => 1,
            Stage::ServerChallenge => 2,
            Stage::PairingSecret => 3,
            Stage::PairChallenge => 4,
            Stage::Done => 5,
        };
        match tag(body, "paired").as_deref() {
            Some("1") => {}
            Some("0") => return Err(PairError::Refused(stage)),
            _ => return Err(PairError::Invalid(format!("no pairing state in the host's answer at step {stage}"))),
        }
        match self.stage {
            Stage::ServerCert => {
                let cert = tag(body, "plaincert").filter(|c| !c.is_empty()).ok_or(PairError::AlreadyInProgress)?;
                let pem = String::from_utf8(unhex(&cert)?).map_err(|_| invalid("the host's certificate is not text"))?;
                let der = CertificateDer::from_pem_slice(pem.as_bytes()).map_err(|_| invalid("the host's certificate is unreadable"))?;
                (self.server_cert_pem, self.server_cert_der) = (pem, der.to_vec());
                self.challenge = random()?;
                let enc = self.ecb(&self.challenge, true);
                Ok(self.send(Stage::ServerChallenge, false, &format!("clientchallenge={}", hex(&enc))))
            }
            Stage::ServerChallenge => {
                let enc = unhex(&tag(body, "challengeresponse").unwrap_or_default())?;
                if enc.len() < 48 || enc.len() % 16 != 0 {
                    return Err(invalid("the host's challenge answer has the wrong length"));
                }
                let plain = self.ecb(&enc, false);
                self.server_response.copy_from_slice(&plain[..32]);
                self.client_secret = random()?;
                let our_der = self.id.cert_der().map_err(PairError::Invalid)?;
                let hash = challenge_hash(&our_der, &plain[32..48], &self.client_secret)?;
                let enc = self.ecb(&hash, true);
                Ok(self.send(Stage::PairingSecret, false, &format!("serverchallengeresp={}", hex(&enc))))
            }
            Stage::PairingSecret => {
                let secret = unhex(&tag(body, "pairingsecret").unwrap_or_default())?;
                if secret.len() <= 16 {
                    return Err(invalid("the host's secret is too short"));
                }
                let (server_secret, signature) = secret.split_at(16);
                if !verify(&self.server_cert_der, server_secret, signature) {
                    return Err(PairError::Impostor);
                }
                if challenge_hash(&self.server_cert_der, &self.challenge, server_secret)? != self.server_response {
                    return Err(PairError::WrongPin);
                }
                let signed = self.id.sign(&self.client_secret).map_err(PairError::Invalid)?;
                let ours = [&self.client_secret[..], &signed].concat();
                Ok(self.send(Stage::PairChallenge, false, &format!("clientpairingsecret={}", hex(&ours))))
            }
            Stage::PairChallenge => Ok(self.send(Stage::Done, true, "phrase=pairchallenge")),
            Stage::Done => Ok(Step::Paired { server_cert_pem: self.server_cert_pem.clone() }),
        }
    }

    /// The host's certificate once it sent it (pin it for the HTTPS step).
    pub fn server_cert_der(&self) -> Option<&[u8]> {
        (!self.server_cert_der.is_empty()).then_some(&self.server_cert_der)
    }

    /// Tells the host to forget an unfinished pairing.
    pub fn unpair(&self) -> Request {
        Request { https: false, path_and_query: format!("/unpair?uniqueid={}&uuid={}", self.id.unique_id(), uuid()) }
    }

    fn send(&mut self, next: Stage, https: bool, args: &str) -> Step {
        self.stage = next;
        Step::Send(self.pair(https, args))
    }

    fn pair(&self, https: bool, args: &str) -> Request {
        Request {
            https,
            path_and_query: format!(
                "/pair?uniqueid={}&uuid={}&devicename={}&updateState=1&{args}",
                self.id.unique_id(),
                uuid(),
                self.device_name
            ),
        }
    }

    /// AES-128-ECB over whole blocks, in place of a copy.
    fn ecb(&self, data: &[u8], encrypt: bool) -> Vec<u8> {
        let aes = Aes128::new(&self.aes_key.into());
        let mut out = data.to_vec();
        let (blocks, _) = out.as_chunks_mut::<16>();
        for chunk in blocks {
            let mut b = (*chunk).into();
            if encrypt { aes.encrypt_block(&mut b) } else { aes.decrypt_block(&mut b) }
            *chunk = b.into();
        }
        out
    }
}

/// SHA-256(challenge ‖ the certificate's signature ‖ secret).
fn challenge_hash(cert_der: &[u8], challenge: &[u8], secret: &[u8]) -> Result<[u8; 32], PairError> {
    let sig = cert_signature(cert_der).ok_or_else(|| invalid("a certificate without a signature"))?;
    Ok(Sha256::digest([challenge, sig, secret].concat()).into())
}

fn invalid(why: &str) -> PairError {
    PairError::Invalid(why.to_owned())
}

fn random<const N: usize>() -> Result<[u8; N], PairError> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|_| invalid("no random numbers"))?;
    Ok(b)
}

/// A fresh UUID's hex, as each request carries.
fn uuid() -> String {
    let mut b: [u8; 16] = random().unwrap_or_default();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    hex(&b)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>, PairError> {
    if !s.len().is_multiple_of(2) {
        return Err(invalid("odd-length hex from the host"));
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| invalid("bad hex from the host"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunshine's side of each step (`nvhttp.cpp`), with its own certificate and the PIN typed in.
    struct Host {
        id: Identity,
        pin: String,
        key: [u8; 16],
        client_cert_der: Vec<u8>,
        server_secret: [u8; 16],
        server_challenge: [u8; 16],
        client_hash: Vec<u8>,
    }

    impl Host {
        fn new(pin: &str) -> Host {
            Host {
                id: Identity::generate().unwrap(),
                pin: pin.into(),
                key: [0; 16],
                client_cert_der: vec![],
                server_secret: [7; 16],
                server_challenge: [9; 16],
                client_hash: vec![],
            }
        }

        fn ecb(&self, data: &[u8], encrypt: bool) -> Vec<u8> {
            let aes = Aes128::new(&self.key.into());
            let mut out = data.to_vec();
            for chunk in out.as_chunks_mut::<16>().0 {
                let mut b = (*chunk).into();
                if encrypt { aes.encrypt_block(&mut b) } else { aes.decrypt_block(&mut b) }
                *chunk = b.into();
            }
            out
        }

        fn arg<'q>(q: &'q str, name: &str) -> &'q str {
            q.split(['?', '&']).find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('='))).unwrap()
        }

        fn answer(&mut self, r: &Request) -> String {
            let q = &r.path_and_query;
            let ok = |extra: String| format!(r#"<root status_code="200"><paired>1</paired>{extra}</root>"#);
            if q.contains("phrase=getservercert") {
                let salt = unhex(Host::arg(q, "salt")).unwrap();
                self.key.copy_from_slice(&Sha256::digest([&salt[..], self.pin.as_bytes()].concat())[..16]);
                let pem = String::from_utf8(unhex(Host::arg(q, "clientcert")).unwrap()).unwrap();
                self.client_cert_der = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap().to_vec();
                ok(format!("<plaincert>{}</plaincert>", hex(self.id.cert_pem().as_bytes())))
            } else if q.contains("clientchallenge=") {
                let challenge = self.ecb(&unhex(Host::arg(q, "clientchallenge")).unwrap(), false);
                let ours = self.id.cert_der().unwrap();
                let hash = challenge_hash(&ours, &challenge, &self.server_secret).unwrap();
                let resp = self.ecb(&[&hash[..], &self.server_challenge].concat(), true);
                ok(format!("<challengeresponse>{}</challengeresponse>", hex(&resp)))
            } else if q.contains("serverchallengeresp=") {
                self.client_hash = self.ecb(&unhex(Host::arg(q, "serverchallengeresp")).unwrap(), false);
                let signed = self.id.sign(&self.server_secret).unwrap();
                ok(format!("<pairingsecret>{}</pairingsecret>", hex(&[&self.server_secret[..], &signed].concat())))
            } else if q.contains("clientpairingsecret=") {
                let s = unhex(Host::arg(q, "clientpairingsecret")).unwrap();
                let (secret, sig) = s.split_at(16);
                let expected = challenge_hash(&self.client_cert_der, &self.server_challenge, secret).unwrap();
                let good = verify(&self.client_cert_der, secret, sig) && expected[..] == self.client_hash[..];
                format!(r#"<root status_code="200"><paired>{}</paired></root>"#, u8::from(good))
            } else {
                assert!(r.https && q.contains("phrase=pairchallenge"));
                ok(String::new())
            }
        }
    }

    fn run(client_pin: &str, host_pin: &str) -> Result<String, PairError> {
        let id = Identity::generate().unwrap();
        let mut host = Host::new(host_pin);
        let (mut p, mut req) = Pairing::start(&id, client_pin, "Couchjet Mac").unwrap();
        assert!(req.path_and_query.contains("devicename=CouchjetMac"));
        loop {
            match p.next(&host.answer(&req))? {
                Step::Send(r) => req = r,
                Step::Paired { server_cert_pem } => {
                    assert_eq!(server_cert_pem, host.id.cert_pem());
                    return Ok(server_cert_pem);
                }
            }
        }
    }

    #[test]
    fn it_pairs_with_a_host_that_has_the_same_pin() {
        assert!(run("4821", "4821").is_ok());
    }

    #[test]
    fn a_different_pin_on_the_host_is_a_wrong_pin() {
        assert_eq!(run("4821", "1111"), Err(PairError::WrongPin));
    }

    #[test]
    fn a_host_already_pairing_or_refusing_says_so() {
        let id = Identity::generate().unwrap();
        let (mut p, _) = Pairing::start(&id, "1", "x").unwrap();
        assert_eq!(p.next(r#"<root status_code="200"><paired>1</paired><plaincert></plaincert></root>"#).unwrap_err(), PairError::AlreadyInProgress);
        let (mut p, _) = Pairing::start(&id, "1", "x").unwrap();
        assert_eq!(p.next(r#"<root status_code="200"><paired>0</paired></root>"#).unwrap_err(), PairError::Refused(1));
        assert!(p.unpair().path_and_query.starts_with("/unpair?uniqueid="));
    }
}
