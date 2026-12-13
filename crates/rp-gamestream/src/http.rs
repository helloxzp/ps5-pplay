//! The host's HTTP and HTTPS sides, blocking. HTTPS carries our certificate and trusts exactly
//! the host certificate kept from pairing: the hosts' certificates are self-signed, so no
//! authority could vouch for them.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

use crate::{Identity, PairError, Pairing, Request, ServerInfo, Step};

const TIMEOUT: Duration = Duration::from_secs(10);
/// `getservercert` is answered only once the PIN is typed into the host.
const PIN_WAIT: Duration = Duration::from_secs(120);

/// `GET path_and_query` on the plain HTTP port.
pub fn get(host: IpAddr, path_and_query: &str, wait: Duration) -> Result<String, String> {
    let mut tcp = connect(host, crate::HTTP_PORT, wait)?;
    exchange(&mut tcp, host, path_and_query)
}

/// `GET path_and_query` over HTTPS as `id`, to the host whose certificate is `pinned` (DER).
pub fn get_tls(host: IpAddr, port: u16, path_and_query: &str, id: &Identity, pinned: &[u8]) -> Result<String, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { cert: pinned.to_vec(), provider }))
        .with_client_auth_cert(vec![id.cert_der()?], id.key_der()?.into())
        .map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), ServerName::IpAddress(host.into())).map_err(|e| e.to_string())?;
    let mut tcp = connect(host, port, TIMEOUT)?;
    let mut tls = rustls::StreamOwned::new(conn, &mut tcp);
    exchange(&mut tls, host, path_and_query)
}

/// What the host says about itself on its HTTP side (`paired` is only right over HTTPS).
pub fn server_info(host: IpAddr, id: &Identity) -> Result<ServerInfo, String> {
    let body = get(host, &format!("/serverinfo?uniqueid={}", id.unique_id()), TIMEOUT)?;
    ServerInfo::parse(&body).ok_or_else(|| "the address answered, but not as a GameStream host".to_owned())
}

/// Pairs with the host at `host` using `pin`, which the person types into the host meanwhile.
/// Returns the host's certificate (PEM) to keep. A failed pairing is called off on the host.
pub fn pair(host: IpAddr, id: &Identity, pin: &str, device_name: &str) -> Result<String, String> {
    let info = server_info(host, id)?;
    if info.generation() < 7 {
        return Err(format!("{} runs GameStream {}, too old to pair with", info.hostname, info.app_version));
    }
    let (mut pairing, mut req) = Pairing::start(id, pin, device_name).map_err(|e| e.to_string())?;
    let mut first = true;
    loop {
        let sent = send(host, info.https_port, &req, id, &pairing, if first { PIN_WAIT } else { TIMEOUT });
        first = false;
        let step = sent.and_then(|body| pairing.next(&body).map_err(|e| e.to_string()));
        match step {
            Ok(Step::Send(next)) => req = next,
            Ok(Step::Paired { server_cert_pem }) => return Ok(server_cert_pem),
            Err(e) => {
                let _ = send(host, info.https_port, &pairing.unpair(), id, &pairing, TIMEOUT);
                return Err(e);
            }
        }
    }
}

fn send(host: IpAddr, https_port: u16, req: &Request, id: &Identity, pairing: &Pairing<'_>, wait: Duration) -> Result<String, String> {
    if req.https {
        let pinned = pairing.server_cert_der().ok_or_else(|| PairError::Invalid("no host certificate to pin".into()).to_string())?;
        get_tls(host, https_port, &req.path_and_query, id, pinned)
    } else {
        get(host, &req.path_and_query, wait)
    }
}

fn connect(host: IpAddr, port: u16, wait: Duration) -> Result<TcpStream, String> {
    let tcp = TcpStream::connect_timeout(&SocketAddr::new(host, port), TIMEOUT).map_err(|e| format!("{host}:{port}: {e}"))?;
    tcp.set_read_timeout(Some(wait)).and_then(|()| tcp.set_write_timeout(Some(TIMEOUT))).map_err(|e| e.to_string())?;
    Ok(tcp)
}

/// One HTTP/1.1 request, `Connection: close`, and the body of the answer (200 only).
fn exchange(s: &mut impl ReadWrite, host: IpAddr, path_and_query: &str) -> Result<String, String> {
    let req = format!("GET {path_and_query} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    // A TLS peer that closes without close_notify still sent the whole body before.
    if let Err(e) = s.read_to_end(&mut raw)
        && raw.is_empty()
    {
        return Err(e.to_string());
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("an answer without headers")?;
    let code = head.split_whitespace().nth(1).unwrap_or("");
    if code != "200" {
        return Err(format!("the host answered HTTP {code}"));
    }
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Ok(dechunk(body));
    }
    Ok(body.to_owned())
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else { break };
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        body = rest[n..].trim_start_matches("\r\n");
    }
    out
}

/// Trusts the one certificate pairing kept; the handshake's signatures are still checked.
#[derive(Debug)]
struct Pinned {
    cert: Vec<u8>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if end_entity.as_ref() == self.cert.as_slice() {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the certificate this host paired with".into()))
        }
    }

    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_joins_chunks() {
        assert_eq!(super::dechunk("5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"), "hello world");
    }
}
