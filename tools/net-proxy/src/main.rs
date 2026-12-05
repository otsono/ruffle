use clap::Parser;
use ruffle_net_proxy::{Config, serve};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::net::TcpListener;

/// A WebSocket proxy that gives Ruffle on the web TCP, TLS and UDP sockets.
///
/// Run it on a server to relay for the players of a site, or on a player's
/// own machine so that the sockets are that machine's own.
#[derive(Parser, Debug)]
struct Opt {
    /// The address to accept WebSocket connections on.
    #[clap(long, default_value = "127.0.0.1:8181")]
    listen: SocketAddr,

    /// A `host:port` that TCP and TLS connections may be made to. Can be
    /// given more than once. `*` allows any.
    #[clap(long = "allow-tcp", value_name = "HOST:PORT")]
    allow_tcp: Vec<String>,

    /// Allow datagram (UDP) sockets, which can send to any address.
    #[clap(long)]
    udp: bool,

    /// Allow listening TCP sockets.
    #[clap(long)]
    listen_sockets: bool,

    /// A web origin that may use the proxy, like `https://example.com`. Can
    /// be given more than once. `*` allows any.
    #[clap(long = "origin", value_name = "ORIGIN")]
    origins: Vec<String>,

    /// An address other machines can reach this proxy's datagram sockets at.
    /// Can be given more than once. Defaults to the local address that
    /// routes to the internet.
    #[clap(long, value_name = "IP")]
    advertise: Vec<IpAddr>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let opt = Opt::parse();
    let listener = TcpListener::bind(opt.listen).await?;
    tracing::info!("Listening on ws://{}", listener.local_addr()?);
    let config = Config {
        allow_tcp: opt.allow_tcp,
        allow_udp: opt.udp,
        allow_listen: opt.listen_sockets,
        origins: opt.origins,
        advertise: opt.advertise,
    };
    serve(listener, Arc::new(config)).await;
    Ok(())
}
