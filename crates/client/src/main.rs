use std::env;
use std::net::TcpStream;
use std::sync::Arc;

use om_client::connect_tls;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::var("OM_SERVER_ADDR")?;
    let server_name = env::var("OM_SERVER_NAME")?;
    let ca_certificate = env::var("OM_SERVER_CA_CERT")?;
    let config = om_client::load_client_config(ca_certificate)?;
    let socket = TcpStream::connect(address)?;
    let mut tls = connect_tls(socket, &server_name, Arc::clone(&config))?;
    tls.conn.complete_io(&mut tls.sock)?;
    Ok(())
}
