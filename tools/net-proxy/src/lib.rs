//! A WebSocket proxy that gives Ruffle on the web the sockets a browser does
//! not have.
//!
//! It serves three kinds of WebSocket, by path:
//!
//! - `/tcp/<host>/<port>`: a TCP connection. Binary messages are the bytes of
//!   the stream, in both directions. This is what Ruffle's `socketProxy`
//!   option expects.
//! - `/tls/<host>/<port>`: the same, with TLS between the proxy and the host.
//! - `/udp`: a datagram socket, with the messages of [`protocol`].
//! - `/listen`: a listening TCP socket and the connections it accepts, with
//!   the messages of [`protocol`].
//!
//! The same program works as a relay run by a site and as a helper run on the
//! player's own machine. Either way it only does what [`Config`] allows.

pub mod protocol;

use futures::{SinkExt, StreamExt};
use protocol::{
    ACCEPTED, BIND, CLOSED, DATA, DATAGRAM, ERROR, LISTEN, PEER, RESOLVE, SIGNAL, put_address,
    take_address,
};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

#[derive(Debug, Default, Clone)]
pub struct Config {
    /// The `host:port` pairs that TCP and TLS connections may be made to.
    /// `*` allows any.
    pub allow_tcp: Vec<String>,
    /// Whether datagram sockets may be opened. They can send to any address,
    /// as peer-to-peer content needs.
    pub allow_udp: bool,
    /// Whether listening TCP sockets may be opened.
    pub allow_listen: bool,
    /// The web origins that may use the proxy, like `https://example.com`.
    /// `*` allows any. A client that sends no `Origin` header is not a web
    /// page, and is always allowed.
    pub origins: Vec<String>,
    /// The addresses other machines can reach this proxy's datagram sockets
    /// at. If empty, the local address that routes to the internet is used.
    pub advertise: Vec<IpAddr>,
}

impl Config {
    fn origin_allowed(&self, origin: Option<&str>) -> bool {
        match origin {
            None => true,
            Some(origin) => self
                .origins
                .iter()
                .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(origin)),
        }
    }

    fn tcp_allowed(&self, host: &str, port: u16) -> bool {
        let target = format!("{host}:{port}");
        self.allow_tcp
            .iter()
            .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(&target))
    }
}

/// The datagram sockets the proxy has open, by port, with a way to send a
/// message to the client of each.
type DatagramSockets = Arc<Mutex<HashMap<u16, tokio::sync::mpsc::UnboundedSender<Vec<u8>>>>>;

enum Route {
    Tcp { host: String, port: u16, tls: bool },
    Udp,
    Listen,
}

fn parse_route(path: &str) -> Option<Route> {
    let mut parts = path.trim_matches('/').split('/');
    match (parts.next()?, parts.next(), parts.next(), parts.next()) {
        ("udp", None, None, None) => Some(Route::Udp),
        ("listen", None, None, None) => Some(Route::Listen),
        (kind @ ("tcp" | "tls"), Some(host), Some(port), None) => Some(Route::Tcp {
            host: host.to_string(),
            port: port.parse().ok()?,
            tls: kind == "tls",
        }),
        _ => None,
    }
}

/// Accepts connections on `listener` until it fails.
pub async fn serve(listener: TcpListener, config: Arc<Config>) {
    let sockets = DatagramSockets::default();
    loop {
        let Ok((stream, from)) = listener.accept().await else {
            return;
        };
        let config = config.clone();
        let sockets = sockets.clone();
        tokio::spawn(async move {
            if let Err(error) = handle(stream, &config, sockets).await {
                tracing::debug!("Connection from {from} ended: {error}");
            }
        });
    }
}

#[expect(
    clippy::result_large_err,
    reason = "the callback's signature is tungstenite's"
)]
async fn handle(
    stream: TcpStream,
    config: &Config,
    sockets: DatagramSockets,
) -> anyhow::Result<()> {
    let mut route = None;
    let callback = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let origin = request
            .headers()
            .get("Origin")
            .and_then(|origin| origin.to_str().ok());
        let refuse = |status: u16, reason: &str| {
            let mut response = ErrorResponse::new(Some(reason.to_string()));
            *response.status_mut() = status.try_into().expect("a valid status");
            Err(response)
        };
        if !config.origin_allowed(origin) {
            return refuse(403, "This origin may not use the proxy");
        }
        route = match parse_route(request.uri().path()) {
            Some(Route::Udp) if !config.allow_udp => {
                return refuse(403, "Datagram sockets are not allowed");
            }
            Some(Route::Listen) if !config.allow_listen => {
                return refuse(403, "Listening sockets are not allowed");
            }
            Some(Route::Tcp { host, port, .. }) if !config.tcp_allowed(&host, port) => {
                return refuse(403, "This host is not allowed");
            }
            None => return refuse(404, "Unknown path"),
            route => route,
        };
        Ok(response)
    };
    let ws = tokio_tungstenite::accept_hdr_async(stream, callback).await?;

    match route.expect("a route was chosen during the handshake") {
        Route::Tcp { host, port, tls } => {
            let stream = TcpStream::connect((host.as_str(), port)).await?;
            if tls {
                let connector = tokio_native_tls::native_tls::TlsConnector::new()?;
                let connector = tokio_native_tls::TlsConnector::from(connector);
                forward_stream(ws, connector.connect(&host, stream).await?).await
            } else {
                forward_stream(ws, stream).await
            }
        }
        Route::Udp => datagram_socket(ws, config, sockets).await,
        Route::Listen => listening_socket(ws).await,
    }
}

/// Forwards bytes between a WebSocket and a stream until either one closes.
async fn forward_stream<S: AsyncRead + AsyncWrite + Unpin>(
    ws: WebSocketStream<TcpStream>,
    stream: S,
) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws.split();
    let (mut read, mut write) = tokio::io::split(stream);
    let mut buffer = vec![0; 65536];
    loop {
        tokio::select! {
            message = ws_read.next() => match message {
                Some(Ok(Message::Binary(data))) => write.write_all(&data).await?,
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            len = read.read(&mut buffer) => match len? {
                0 => break,
                len => ws_write.send(Message::Binary(buffer[..len].to_vec().into())).await?,
            },
        }
    }
    let _ = write.shutdown().await;
    let _ = ws_write.close().await;
    Ok(())
}

/// Returns the local address that packets to the internet are sent from.
fn route_address() -> Option<IpAddr> {
    // NOTE: Connecting a UDP socket doesn't send anything, it only selects the route.
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect("192.0.2.1:9").ok()?;
    Some(probe.local_addr().ok()?.ip())
}

async fn datagram_socket(
    ws: WebSocketStream<TcpStream>,
    config: &Config,
    sockets: DatagramSockets,
) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws.split();

    let socket = loop {
        let Some(message) = ws_read.next().await else {
            return Ok(());
        };
        let Message::Binary(data) = message? else {
            continue;
        };
        let requested = match data.split_first() {
            Some((&BIND, rest)) => take_address(rest).map(|(address, _)| address),
            _ => None,
        };
        let bound = match requested {
            Some(address) => UdpSocket::bind(address).await.map_err(|e| e.to_string()),
            None => Err("Expected a bind message".to_string()),
        };
        match bound {
            Ok(socket) => break socket,
            Err(error) => {
                let mut message = vec![ERROR];
                message.extend_from_slice(error.as_bytes());
                ws_write.send(Message::Binary(message.into())).await?;
                return Ok(());
            }
        }
    };

    let local = socket.local_addr()?;
    let mut bound = vec![BIND];
    put_address(&mut bound, local);
    let reachable: Vec<IpAddr> = if !config.advertise.is_empty() {
        config.advertise.clone()
    } else if !local.ip().is_unspecified() {
        vec![local.ip()]
    } else {
        vec![route_address().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))]
    };
    for &ip in &reachable {
        put_address(&mut bound, SocketAddr::new(ip, local.port()));
    }
    ws_write.send(Message::Binary(bound.into())).await?;

    // The addresses a datagram from another socket of this proxy comes from.
    let mut own: HashSet<IpAddr> = reachable.into_iter().collect();
    own.extend(route_address());
    let is_own = |ip: IpAddr| ip.is_loopback() || own.contains(&ip);
    // The sockets of this proxy that this one's client was told about.
    let mut introduced: HashSet<u16> = HashSet::new();
    let (to_client, mut for_client) = tokio::sync::mpsc::unbounded_channel();
    sockets
        .lock()
        .expect("no panics while locked")
        .insert(local.port(), to_client);
    // Takes the socket off the list when this function returns.
    struct Registered(DatagramSockets, u16);
    impl Drop for Registered {
        fn drop(&mut self) {
            if let Ok(mut sockets) = self.0.lock() {
                sockets.remove(&self.1);
            }
        }
    }
    let _registered = Registered(sockets.clone(), local.port());

    let mut buffer = vec![0; 65536];
    loop {
        tokio::select! {
            Some(message) = for_client.recv() => {
                ws_write.send(Message::Binary(message.into())).await?;
            }
            message = ws_read.next() => {
                let data = match message {
                    Some(Ok(Message::Binary(data))) => data,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                match data.split_first() {
                    Some((&DATAGRAM, rest)) => {
                        if let Some((to, payload)) = take_address(rest) {
                            // An error here only concerns this datagram.
                            let _ = socket.send_to(payload, to).await;
                        }
                    }
                    Some((&SIGNAL, rest)) if rest.len() >= 2 => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let mut signal = vec![SIGNAL];
                        signal.extend_from_slice(&local.port().to_be_bytes());
                        signal.extend_from_slice(&rest[2..]);
                        let sockets = sockets.lock().expect("no panics while locked");
                        if let Some(far) = sockets.get(&port) {
                            let _ = far.send(signal);
                        }
                    }
                    Some((&RESOLVE, rest)) if rest.len() >= 2 => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let host = String::from_utf8_lossy(&rest[2..]).into_owned();
                        let mut answer = vec![RESOLVE];
                        // The socket is IPv4 unless it was bound to an IPv6 address.
                        let found = tokio::net::lookup_host((host.as_str(), port))
                            .await
                            .ok()
                            .and_then(|mut found| {
                                found.find(|address| address.is_ipv4() == local.is_ipv4())
                            });
                        if let Some(address) = found {
                            put_address(&mut answer, address);
                        }
                        ws_write.send(Message::Binary(answer.into())).await?;
                    }
                    _ => {}
                }
            }
            received = socket.recv_from(&mut buffer) => {
                // An error here only concerns a single datagram.
                if let Ok((len, from)) = received {
                    let from_own_socket = from.port() != local.port()
                        && is_own(from.ip())
                        && sockets
                            .lock()
                            .expect("no panics while locked")
                            .contains_key(&from.port());
                    if from_own_socket && introduced.insert(from.port()) {
                        let mut peer = vec![PEER];
                        put_address(&mut peer, from);
                        peer.push(u8::from(local.port() < from.port()));
                        ws_write.send(Message::Binary(peer.into())).await?;
                    }
                    let mut message = vec![DATAGRAM];
                    put_address(&mut message, from);
                    message.extend_from_slice(&buffer[..len]);
                    ws_write.send(Message::Binary(message.into())).await?;
                }
            }
        }
    }
    let _ = ws_write.close().await;
    Ok(())
}

/// What a task that reads an accepted connection reports.
enum FromConnection {
    Data(u32, Vec<u8>),
    Closed(u32),
}

async fn listening_socket(ws: WebSocketStream<TcpStream>) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws.split();

    let listener = loop {
        let Some(message) = ws_read.next().await else {
            return Ok(());
        };
        let Message::Binary(data) = message? else {
            continue;
        };
        let requested = match data.split_first() {
            Some((&BIND, rest)) => take_address(rest).map(|(address, _)| address),
            _ => None,
        };
        let bound = match requested {
            Some(address) => TcpListener::bind(address).await.map_err(|e| e.to_string()),
            None => Err("Expected a bind message".to_string()),
        };
        match bound {
            Ok(listener) => break listener,
            Err(error) => {
                let mut message = vec![ERROR];
                message.extend_from_slice(error.as_bytes());
                ws_write.send(Message::Binary(message.into())).await?;
                return Ok(());
            }
        }
    };
    let mut bound = vec![BIND];
    put_address(&mut bound, listener.local_addr()?);
    ws_write.send(Message::Binary(bound.into())).await?;

    let mut listening = false;
    let mut next_id = 0u32;
    // The writing half of each connection. Dropping one closes the connection.
    let mut connections: HashMap<u32, tokio::net::tcp::OwnedWriteHalf> = HashMap::new();
    let (from_connections, mut reports) = tokio::sync::mpsc::unbounded_channel();
    loop {
        tokio::select! {
            message = ws_read.next() => {
                let data = match message {
                    Some(Ok(Message::Binary(data))) => data,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                let Some((&kind, rest)) = data.split_first() else {
                    continue;
                };
                if kind == LISTEN {
                    listening = true;
                    continue;
                }
                let Some(id) = rest.get(..4).and_then(|id| <[u8; 4]>::try_from(id).ok()) else {
                    continue;
                };
                let id = u32::from_be_bytes(id);
                match kind {
                    DATA => {
                        if let Some(write) = connections.get_mut(&id)
                            && write.write_all(&rest[4..]).await.is_err()
                        {
                            connections.remove(&id);
                        }
                    }
                    CLOSED => {
                        connections.remove(&id);
                    }
                    _ => {}
                }
            }
            accepted = listener.accept(), if listening => {
                let Ok((stream, remote)) = accepted else {
                    continue;
                };
                let id = next_id;
                next_id += 1;
                let mut message = vec![ACCEPTED];
                message.extend_from_slice(&id.to_be_bytes());
                put_address(&mut message, stream.local_addr()?);
                put_address(&mut message, remote);
                ws_write.send(Message::Binary(message.into())).await?;

                let (mut read, write) = stream.into_split();
                connections.insert(id, write);
                let reports = from_connections.clone();
                tokio::spawn(async move {
                    let mut buffer = vec![0; 65536];
                    loop {
                        match read.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(len) => {
                                let data = buffer[..len].to_vec();
                                if reports.send(FromConnection::Data(id, data)).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    let _ = reports.send(FromConnection::Closed(id));
                });
            }
            Some(report) = reports.recv() => {
                let message = match report {
                    FromConnection::Data(id, data) => {
                        let mut message = vec![DATA];
                        message.extend_from_slice(&id.to_be_bytes());
                        message.extend_from_slice(&data);
                        message
                    }
                    FromConnection::Closed(id) => {
                        // If this end closed it first, the client already knows.
                        if connections.remove(&id).is_none() {
                            continue;
                        }
                        let mut message = vec![CLOSED];
                        message.extend_from_slice(&id.to_be_bytes());
                        message
                    }
                };
                ws_write.send(Message::Binary(message.into())).await?;
            }
        }
    }
    let _ = ws_write.close().await;
    Ok(())
}
