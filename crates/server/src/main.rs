use om_server::app::AppState;
use om_server::network::run_connection;
use om_server::tls::load_server_config;
use std::env;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::var("OM_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:7443".into());
    let certificate = env::var("OM_SERVER_CERT")?;
    let private_key = env::var("OM_SERVER_KEY")?;
    let database_path =
        env::var("OM_DATABASE_PATH").unwrap_or_else(|_| "offline_messenger.sqlite3".to_owned());
    let config = load_server_config(certificate, private_key)?;
    let acceptor = TlsAcceptor::from(config);
    let state = AppState::open(database_path)?;
    let listener = TcpListener::bind(address).await?;

    loop {
        match listener.accept().await {
            Ok((socket, peer)) => {
                let acceptor = acceptor.clone();
                let state = state.clone();
                tokio::spawn(async move {
                    run_connection(socket, peer, acceptor, state).await;
                });
            }
            Err(_) => eprintln!("TCP accept failed"),
        }
    }
}
