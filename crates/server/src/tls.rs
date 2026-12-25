//! TLS 1.3 transport support for the server.

use std::fs::File;
use std::io::{self, BufReader};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// Builds a TLS 1.3 server configuration from PEM certificate and private key files.
pub fn load_server_config(
    certificate_path: impl AsRef<Path>,
    private_key_path: impl AsRef<Path>,
) -> Result<Arc<ServerConfig>, TlsConfigError> {
    let certificates = rustls_pemfile::certs(&mut BufReader::new(File::open(certificate_path)?))
        .collect::<Result<Vec<CertificateDer<'static>>, _>>()?;
    if certificates.is_empty() {
        return Err(TlsConfigError::MissingCertificate);
    }

    let private_key =
        rustls_pemfile::private_key(&mut BufReader::new(File::open(private_key_path)?))?
            .ok_or(TlsConfigError::MissingPrivateKey)?;
    let mut config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])?
    .with_no_client_auth()
    .with_single_cert(certificates, private_key)?;
    config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(Arc::new(config))
}

/// Accepts TLS on an already accepted TCP stream.
pub fn accept_tls(
    stream: TcpStream,
    config: Arc<ServerConfig>,
) -> Result<StreamOwned<ServerConnection, TcpStream>, rustls::Error> {
    let connection = ServerConnection::new(config)?;
    Ok(StreamOwned::new(connection, stream))
}

/// Errors while loading the server's TLS identity.
#[derive(Debug, thiserror::Error)]
pub enum TlsConfigError {
    /// A certificate, key, or PEM file could not be read.
    #[error("TLS identity file could not be read")]
    Io(#[from] io::Error),
    /// The certificate file contained no certificates.
    #[error("TLS certificate file contains no certificates")]
    MissingCertificate,
    /// The key file contained no supported private key.
    #[error("TLS private key file contains no supported private key")]
    MissingPrivateKey,
    /// Rustls rejected the certificate and key pair or protocol configuration.
    #[error("TLS certificate, key, or protocol configuration is invalid")]
    Certificate(#[from] rustls::Error),
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::thread;

    use rcgen::generate_simple_self_signed;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{ServerConfig, StreamOwned};

    use super::accept_tls;

    struct CapturedTcpStream {
        stream: TcpStream,
        written: Vec<u8>,
    }

    impl Read for CapturedTcpStream {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.stream.read(buffer)
        }
    }

    impl Write for CapturedTcpStream {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            let written = self.stream.write(buffer)?;
            self.written.extend_from_slice(&buffer[..written]);
            Ok(written)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.stream.flush()
        }
    }

    fn test_server_config() -> (Arc<ServerConfig>, CertificateDer<'static>) {
        let generated = generate_simple_self_signed(vec!["localhost".into()])
            .expect("test certificate should be generated");
        let certificate = generated.cert.der().clone();
        let key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()));
        let mut config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 should be supported")
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key)
        .expect("test identity should be valid");
        config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        config.send_tls13_tickets = 0;
        (Arc::new(config), certificate)
    }

    fn client_config(certificate: CertificateDer<'static>) -> Arc<rustls::ClientConfig> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(certificate).expect("test root should be valid");
        Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("TLS 1.3 should be supported")
            .with_root_certificates(roots)
            .with_no_client_auth(),
        )
    }

    fn exchange(config: Arc<ServerConfig>, client_config: Arc<rustls::ClientConfig>) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener should bind");
        let address = listener
            .local_addr()
            .expect("listener address should exist");
        let server = thread::spawn(move || {
            let (socket, _) = listener.accept().expect("client should connect");
            let mut tls = accept_tls(socket, config).expect("TLS server should initialize");
            let mut payload = [0; 32];
            tls.read_exact(&mut payload)
                .expect("client marker should arrive over TLS");
            assert_eq!(&payload, b"application-payload-in-cleartext");
        });

        let socket = TcpStream::connect(address).expect("client should connect");
        let server_name = "localhost".try_into().expect("server name should be valid");
        let connection = rustls::ClientConnection::new(client_config, server_name)
            .expect("TLS client should initialize");
        let captured = CapturedTcpStream {
            stream: socket,
            written: Vec::new(),
        };
        let mut tls = StreamOwned::new(connection, captured);
        tls.write_all(b"application-payload-in-cleartext")
            .expect("TLS marker should be sent");
        let mut exporter = [0; 32];
        tls.conn
            .export_keying_material(&mut exporter, b"om-test-exporter", None)
            .expect("TLS exporter should be available");
        assert_eq!(tls.sock.written.first(), Some(&0x16));
        assert!(
            !tls.sock
                .written
                .windows(b"application-payload-in-cleartext".len())
                .any(|window| window == b"application-payload-in-cleartext")
        );
        server.join().expect("server thread should finish");
        exporter.to_vec()
    }

    #[test]
    fn successive_connections_use_distinct_tls_exporters() {
        let (config, certificate) = test_server_config();
        let first = exchange(config.clone(), client_config(certificate.clone()));
        let second = exchange(config, client_config(certificate));
        assert_ne!(first, second);
    }

    #[test]
    fn client_rejects_an_untrusted_certificate() {
        let (config, _certificate) = test_server_config();
        let generated = generate_simple_self_signed(vec!["localhost".into()])
            .expect("untrusted test certificate should be generated");
        let untrusted = client_config(generated.cert.der().clone());

        let listener = TcpListener::bind("127.0.0.1:0").expect("listener should bind");
        let address = listener
            .local_addr()
            .expect("listener address should exist");
        let server = thread::spawn(move || {
            let (socket, _) = listener.accept().expect("client should connect");
            if let Ok(mut tls) = accept_tls(socket, config) {
                let mut byte = [0; 1];
                let _ = tls.read(&mut byte);
            }
        });

        let socket = TcpStream::connect(address).expect("client should connect");
        let server_name = "localhost".try_into().expect("server name should be valid");
        let connection = rustls::ClientConnection::new(untrusted, server_name)
            .expect("TLS client should initialize");
        let mut tls = StreamOwned::new(connection, socket);
        assert!(tls.write_all(&[7]).is_err());
        server.join().expect("server thread should finish");
    }
}
