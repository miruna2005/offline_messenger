//! TLS transport support for the client.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

use om_common::protocol::{ClientRequest, FrameError, ServerFrame, read_frame, write_frame};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection as RustlsClientConnection, StreamOwned};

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
) -> Result<StreamOwned<RustlsClientConnection, TcpStream>, TlsConnectError> {
    let server_name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| TlsConnectError::InvalidServerName)?;
    let connection = RustlsClientConnection::new(config, server_name)?;
    Ok(StreamOwned::new(connection, stream))
}

/// A connected client that sends protocol requests and preserves early events.
pub struct MessagingClient {
    stream: StreamOwned<RustlsClientConnection, TcpStream>,
    pending_events: VecDeque<ServerFrame>,
}

impl MessagingClient {
    /// Connects to the configured server with explicit certificate trust.
    pub fn connect(
        address: &str,
        server_name: &str,
        ca_certificate_path: impl AsRef<Path>,
    ) -> Result<Self, MessagingClientError> {
        let config = load_client_config(ca_certificate_path)?;
        let socket = TcpStream::connect(address)?;
        let mut stream = connect_tls(socket, server_name, config)?;
        stream.conn.complete_io(&mut stream.sock)?;
        Ok(Self {
            stream,
            pending_events: VecDeque::new(),
        })
    }

    /// Sends one request and waits for its response, buffering earlier events.
    pub fn send_request(
        &mut self,
        request: &ClientRequest,
    ) -> Result<ServerFrame, MessagingClientError> {
        write_frame(&mut self.stream, request)?;
        let request_id = request.request_id();
        loop {
            let frame = read_frame(&mut self.stream)?;
            match frame {
                response @ ServerFrame::Response {
                    request_id: response_id,
                    ..
                } if response_id == request_id => return Ok(response),
                event @ ServerFrame::Event { .. } => self.pending_events.push_back(event),
                ServerFrame::Response { .. } => {
                    return Err(MessagingClientError::UnexpectedResponse);
                }
            }
        }
    }

    /// Reads the next server frame, returning buffered early events first.
    pub fn receive_frame(&mut self) -> Result<ServerFrame, MessagingClientError> {
        match self.pending_events.pop_front() {
            Some(frame) => Ok(frame),
            None => Ok(read_frame(&mut self.stream)?),
        }
    }

    /// Returns an event buffered while waiting for a request response.
    pub fn take_event(&mut self) -> Option<ServerFrame> {
        self.pending_events.pop_front()
    }
}

/// Errors while using the framed client connection.
#[derive(Debug, thiserror::Error)]
pub enum MessagingClientError {
    /// TCP I/O failed.
    #[error("client connection I/O failed")]
    Io(#[from] io::Error),
    /// TLS connection setup or certificate validation failed.
    #[error(transparent)]
    Tls(#[from] TlsConnectError),
    /// Trusted root configuration could not be loaded.
    #[error(transparent)]
    TlsConfig(#[from] TlsConfigError),
    /// Application frame encoding or decoding failed.
    #[error(transparent)]
    Frame(#[from] FrameError),
    /// The server responded to a different outstanding request.
    #[error("server returned a response for an unexpected request")]
    UnexpectedResponse,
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
