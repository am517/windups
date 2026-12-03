//! Windup-to-windup traffic: rustls with hybrid post-quantum X25519+ML-KEM
//! (`X25519MLKEM768`, aws-lc-rs provider, prefer-post-quantum). A pre-shared key
//! is used only to wrap a certificate bundle for offline pairing, never as the
//! standing transport.
use super::keys::Secret;
use super::secret::{unwrap_pairing, wrap_pairing};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use std::io::{Read, Write};
use std::sync::Arc;

/// A rustls identity: a self-signed certificate and its private key (DER).
pub struct Identity {
    pub name: String,
    cert: CertificateDer<'static>,
    leaf: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    pub fn generate(name: &str) -> Result<Self, String> {
        let ca_key = rcgen::KeyPair::generate().map_err(|_| "cert_failed".to_string())?;
        let mut ca_params = rcgen::CertificateParams::new(vec![format!("{name}-ca")])
            .map_err(|_| "cert_failed".to_string())?;
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let ca = ca_params
            .self_signed(&ca_key)
            .map_err(|_| "cert_failed".to_string())?;
        let issuer = rcgen::Issuer::from_params(&ca_params, &ca_key);
        let leaf_key = rcgen::KeyPair::generate().map_err(|_| "cert_failed".to_string())?;
        let mut leaf = rcgen::CertificateParams::new(vec![name.to_string()])
            .map_err(|_| "cert_failed".to_string())?;
        leaf.distinguished_name
            .push(rcgen::DnType::CommonName, name);
        leaf.is_ca = rcgen::IsCa::NoCa;
        leaf.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyEncipherment,
        ];
        leaf.extended_key_usages = vec![
            rcgen::ExtendedKeyUsagePurpose::ServerAuth,
            rcgen::ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let cert = leaf
            .signed_by(&leaf_key, &issuer)
            .map_err(|_| "cert_failed".to_string())?;
        Ok(Self {
            name: name.to_string(),
            // The pairing bundle is the CA: the peer pins it and we present the leaf.
            cert: ca.der().clone(),
            leaf: cert.der().clone(),
            key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
        })
    }

    pub fn certificate_der(&self) -> &CertificateDer<'static> {
        // The pinned trust root (our CA), exchanged during pairing.
        &self.cert
    }

    /// Pairing bundle: the CA certificate, wrapped with a PSK for offline exchange.
    pub fn bundle(&self) -> &[u8] {
        &self.cert
    }
}

/// Wrap this identity's certificate for an out-of-band exchange.
pub fn pairing_message(psk: &Secret, id: &Identity) -> Result<Vec<u8>, String> {
    wrap_pairing(psk, id.bundle())
}

pub fn pairing_accept(psk: &Secret, message: &[u8]) -> Result<CertificateDer<'static>, String> {
    let der = unwrap_pairing(psk, message)?;
    Ok(CertificateDer::from(der))
}

fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

/// rustls client for a already-paired peer (its certificate is pinned as the only trust root).
pub fn client_config(
    self_id: &Identity,
    peer: CertificateDer<'static>,
) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    roots.add(peer).map_err(|_| "trust_failed".to_string())?;
    let cfg = ClientConfig::builder_with_provider(provider().into())
        .with_safe_default_protocol_versions()
        .map_err(|_| "tls_config".to_string())?
        .with_root_certificates(roots)
        .with_client_auth_cert(vec![self_id.leaf.clone()], self_id.key.clone_key())
        .map_err(|_| "tls_config".to_string())?;
    Ok(Arc::new(cfg))
}

pub fn server_config(
    self_id: &Identity,
    peer: CertificateDer<'static>,
) -> Result<Arc<ServerConfig>, String> {
    let mut roots = RootCertStore::empty();
    roots.add(peer).map_err(|_| "trust_failed".to_string())?;
    let auth = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots),
        provider().into(),
    )
    .build()
    .map_err(|_| "tls_config".to_string())?;
    let cfg = ServerConfig::builder_with_provider(provider().into())
        .with_safe_default_protocol_versions()
        .map_err(|_| "tls_config".to_string())?
        .with_client_cert_verifier(auth)
        .with_single_cert(vec![self_id.leaf.clone()], self_id.key.clone_key())
        .map_err(|_| "tls_config".to_string())?;
    Ok(Arc::new(cfg))
}

/// The name of the negotiated key-exchange group, if the handshake is done.
pub fn kx_group_name(conn: &impl Kx) -> Option<&'static str> {
    conn.kx_name()
}

pub trait Kx {
    fn kx_name(&self) -> Option<&'static str>;
}

impl Kx for ClientConnection {
    fn kx_name(&self) -> Option<&'static str> {
        self.negotiated_key_exchange_group()
            .map(|g| g.name().as_str().unwrap_or("unknown"))
    }
}

impl Kx for ServerConnection {
    fn kx_name(&self) -> Option<&'static str> {
        self.negotiated_key_exchange_group()
            .map(|g| g.name().as_str().unwrap_or("unknown"))
    }
}

pub fn client_conn(cfg: Arc<ClientConfig>, server_name: &str) -> Result<ClientConnection, String> {
    let name =
        ServerName::try_from(server_name.to_string()).map_err(|_| "server_name".to_string())?;
    ClientConnection::new(cfg, name).map_err(|_| "tls_connect".to_string())
}

pub fn server_conn(cfg: Arc<ServerConfig>) -> Result<ServerConnection, String> {
    ServerConnection::new(cfg).map_err(|_| "tls_accept".to_string())
}

pub type ClientStream<S> = StreamOwned<ClientConnection, S>;
pub type ServerStream<S> = StreamOwned<ServerConnection, S>;

pub fn client_stream<S: Read + Write>(
    cfg: Arc<ClientConfig>,
    server_name: &str,
    sock: S,
) -> Result<ClientStream<S>, String> {
    Ok(StreamOwned::new(client_conn(cfg, server_name)?, sock))
}

pub fn server_stream<S: Read + Write>(
    cfg: Arc<ServerConfig>,
    sock: S,
) -> Result<ServerStream<S>, String> {
    Ok(StreamOwned::new(server_conn(cfg)?, sock))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::Secret;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    #[test]
    fn rustls_handshake_uses_x25519_mlkem_and_psk_is_only_for_pairing() {
        let alice = Identity::generate("alice.windup").unwrap();
        let bob = Identity::generate("bob.windup").unwrap();
        let psk = Secret::random().unwrap();
        let wrapped = pairing_message(&psk, &alice).unwrap();
        let alice_cert = pairing_accept(&psk, &wrapped).unwrap();
        assert_eq!(alice_cert.as_ref(), alice.certificate_der().as_ref());
        assert!(pairing_accept(&Secret::random().unwrap(), &wrapped).is_err());

        let server_cfg = server_config(&bob, alice.certificate_der().clone()).unwrap();
        let client_cfg = client_config(&alice, bob.certificate_der().clone()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            let mut s = server_stream(server_cfg, sock).unwrap();
            s.write_all(b"hello").unwrap();
            s.flush().unwrap();
            s.conn.negotiated_key_exchange_group().map(|g| g.name())
        });
        let sock = TcpStream::connect(addr).unwrap();
        let mut c = client_stream(client_cfg, "bob.windup", sock).unwrap();
        let mut buf = [0u8; 5];
        c.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"hello");
        let client_kx = c
            .conn
            .negotiated_key_exchange_group()
            .map(|g| g.name())
            .expect("handshake should name a group");
        let server_kx = srv.join().unwrap().expect("server handshake");
        assert_eq!(client_kx, server_kx);
        assert_eq!(
            format!("{client_kx:?}"),
            "X25519MLKEM768",
            "hybrid post-quantum key exchange must be the one rustls prefers"
        );
    }
}
