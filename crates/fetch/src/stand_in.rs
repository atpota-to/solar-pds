//! What stands in for other servers in this crate's own tests: one that speaks TLS as any
//! name under `example.com`, and settings that trust it. `tests/tls` says where its
//! certificate comes from.

use crate::Error;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

/// Only the authority made for these tests.
pub(crate) fn test_roots() -> Arc<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(
            &include_bytes!("../tests/tls/authority.der")[..],
        ))
        .unwrap();
    Arc::new(roots)
}

/// Settings that trust [`test_roots`].
pub(crate) fn test_tls() -> Result<Arc<ClientConfig>, Error> {
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(test_roots())
            .with_no_client_auth();
    Ok(Arc::new(config))
}

/// The settings of a server for `*.example.com`.
pub(crate) fn server_tls() -> Arc<ServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                &include_bytes!("../tests/tls/server.der")[..],
            )],
            PrivatePkcs8KeyDer::from(&include_bytes!("../tests/tls/server.key.der")[..]).into(),
        )
        .unwrap();
    Arc::new(config)
}

/// The server's side of a connection.
pub(crate) type Accepted = StreamOwned<ServerConnection, TcpStream>;

/// A connection accepted, its handshake still to come.
pub(crate) fn accept_tls(listener: &TcpListener, settings: Arc<ServerConfig>) -> Accepted {
    let (stream, _) = listener.accept().unwrap();
    StreamOwned::new(ServerConnection::new(settings).unwrap(), stream)
}
