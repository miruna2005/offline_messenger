//! TLS transport support for the client.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

use om_common::protocol::{
    ClientRequest, FrameError, Message, ServerFrame, read_frame, write_frame,
};
use rusqlite::{Connection, params};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection as RustlsClientConnection, StreamOwned};
use uuid::Uuid;
/// Local persistent store used to suppress duplicate delivery events.
pub struct MessageInbox {
    connection: Connection,
}

impl MessageInbox {
    /// Opens a local message inbox and creates its table if needed.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MessageInboxError> {
        Self::from_connection(Connection::open(path)?)
    }

    /// Creates an isolated in-memory inbox, primarily for tests.
    pub fn in_memory() -> Result<Self, MessageInboxError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, MessageInboxError> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS received_messages (
                message_id TEXT PRIMARY KEY NOT NULL,
                sender_id TEXT NOT NULL,
                recipient_id TEXT NOT NULL,
                body TEXT NOT NULL,
                sent_at TEXT NOT NULL,
                reply_to TEXT
            );",
        )?;
        Ok(Self { connection })
    }

    /// Persists a message once and reports whether it was new to this inbox.
    pub fn record_delivery(&mut self, message: &Message) -> Result<bool, MessageInboxError> {
        let inserted = self.connection.execute(
            "INSERT INTO received_messages
                (message_id, sender_id, recipient_id, body, sent_at, reply_to)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(message_id) DO NOTHING",
            params![
                message.message_id.to_string(),
                message.sender_id.to_string(),
                message.recipient_id.to_string(),
                message.body,
                message.sent_at,
                message.reply_to.map(|id| id.to_string())
            ],
        )?;
        Ok(inserted == 1)
    }
}

/// Errors while storing locally received messages.
#[derive(Debug, thiserror::Error)]
pub enum MessageInboxError {
    /// Local SQLite operation failed.
    #[error("local message inbox operation failed")]
    Storage(#[from] rusqlite::Error),
}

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

    /// Persists an incoming delivery once and ACKs it, including duplicate events.
    pub fn record_delivery_and_acknowledge(
        &mut self,
        inbox: &mut MessageInbox,
        message: &Message,
    ) -> Result<(bool, ServerFrame), MessagingClientError> {
        let is_new = inbox.record_delivery(message)?;
        let response = self.send_request(&ClientRequest::AckMessage {
            request_id: Uuid::new_v4(),
            message_id: message.message_id,
        })?;
        Ok((is_new, response))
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
    /// Local message persistence failed before acknowledgement.
    #[error(transparent)]
    Inbox(#[from] MessageInboxError),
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

#[cfg(test)]
mod tests {
    use std::fs;

    use om_common::protocol::Message;
    use uuid::Uuid;

    use super::MessageInbox;

    #[test]
    fn delivery_deduplication_survives_inbox_reopen() {
        let path = std::env::temp_dir().join(format!("om-inbox-{}.sqlite3", Uuid::new_v4()));
        let message = Message {
            message_id: Uuid::new_v4(),
            sender_id: Uuid::new_v4(),
            recipient_id: Uuid::new_v4(),
            body: "offline message".into(),
            sent_at: "2026-01-02T03:04:05Z".into(),
            reply_to: None,
        };

        {
            let mut inbox = MessageInbox::open(&path).expect("local inbox should open");
            assert!(
                inbox
                    .record_delivery(&message)
                    .expect("first delivery should persist")
            );
            assert!(
                !inbox
                    .record_delivery(&message)
                    .expect("duplicate delivery should be recognized")
            );
        }
        {
            let mut inbox = MessageInbox::open(&path).expect("local inbox should reopen");
            assert!(
                !inbox
                    .record_delivery(&message)
                    .expect("replayed delivery should remain a duplicate after reconnect")
            );
        }
        fs::remove_file(path).expect("temporary inbox should be removed");
    }
}
