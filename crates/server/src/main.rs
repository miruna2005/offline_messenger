use std::env;
use std::net::TcpListener;
use std::thread;

use om_server::tls::{accept_tls, load_server_config};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::var("OM_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:7443".into());
    let certificate = env::var("OM_SERVER_CERT")?;
    let private_key = env::var("OM_SERVER_KEY")?;
    let config = load_server_config(certificate, private_key)?;
    let listener = TcpListener::bind(address)?;

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let config = config.clone();
                thread::spawn(move || match accept_tls(stream, config) {
                    Ok(mut tls) => {
                        if let Err(error) = tls.conn.complete_io(&mut tls.sock) {
                            eprintln!("TLS handshake failed: {error}");
                        }
                    }
                    Err(error) => eprintln!("TLS connection setup failed: {error}"),
                });
            }
            Err(error) => eprintln!("TCP accept failed: {error}"),
        }
    }
    Ok(())
}
