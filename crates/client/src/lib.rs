//! TLS transport support for the client.

use std::fs::File;
use std::io::{self, BufReader};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

/// Builds a TLS 1.3 client configuration that trusts only the supplied PEM CA file.
pub fn load_client_config(
    ca_certificate_path: impl AsRef<Path>,
) -> Result<Arc<ClientConfig>, TlsConfigError> {
    let certificates = rustls_pemfile::certs(&mut BufReader::new(File::open(ca_certificate_path)?))
        .collect::<Result<Vec<CertificateDer<'static>>, _>>()?;
    if certificates.is_empty() {
        return Err(TlsConfigError::MissingCertificate);
    }

    let mut roots = rustls::RootCertStore::empty();
    for certificate in certificates {
        roots.add(certificate)?;
    }
    Ok(Arc::new(
        ClientConfig::builder_with_provider(
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth(),
    ))
}

/// Starts a verified TLS 1.3 connection over an established TCP stream.
pub fn connect_tls(
    stream: TcpStream,
    server_name: &str,
    config: Arc<ClientConfig>,
) -> Result<StreamOwned<ClientConnection, TcpStream>, TlsConnectError> {
    let server_name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| TlsConnectError::InvalidServerName)?;
    let connection = ClientConnection::new(config, server_name)?;
    Ok(StreamOwned::new(connection, stream))
}

/// Errors while loading the client's trust roots.
#[derive(Debug, thiserror::Error)]
pub enum TlsConfigError {
    /// A CA certificate file could not be read.
    #[error("TLS trust file could not be read")]
    Io(#[from] io::Error),
    /// The trust file contained no certificates.
    #[error("TLS trust file contains no certificates")]
    MissingCertificate,
    /// A certificate could not be added as a root.
    #[error("TLS trust certificate is invalid")]
    Certificate(#[from] rustls::Error),
}

/// Errors while initializing a TLS connection.
#[derive(Debug, thiserror::Error)]
pub enum TlsConnectError {
    /// The configured DNS name is invalid.
    #[error("TLS server name is invalid")]
    InvalidServerName,
    /// Rustls could not initialize the connection.
    #[error("TLS connection could not be initialized")]
    Rustls(#[from] rustls::Error),
}
