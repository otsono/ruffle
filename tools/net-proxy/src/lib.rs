//! A WebSocket proxy that gives Ruffle on the web the sockets a browser does
//! not have.
//!
//! It serves these kinds of WebSocket, by path:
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
    ACCEPTED, BIND, CLOSED, DATA, DATAGRAM, ERROR, LISTEN, RESOLVE, put_address, take_address,
};
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// How long a client has to complete the WebSocket handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long connecting to a host or resolving a name may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest WebSocket message a client may send.
const MAX_MESSAGE_SIZE: usize = 1 << 20;
/// How many connections a listening socket keeps open at once.
const MAX_ACCEPTED: usize = 64;
/// How many messages may wait to be written to one accepted connection
/// before it is closed for not reading them.
const ACCEPTED_BACKLOG: usize = 64;
/// What sending a datagram costs on top of its payload, in bytes of the
/// datagram allowance. This also limits how many tiny datagrams can be sent.
const DATAGRAM_OVERHEAD: u32 = 64;

#[derive(Debug, Clone)]
pub struct Config {
    /// The `host:port` pairs that TCP and TLS connections may be made to.
    /// `*` allows any public address.
    pub allow_tcp: Vec<String>,
    /// Whether datagram sockets may be opened. They can send to any public
    /// address, as peer-to-peer content needs.
    pub allow_udp: bool,
    /// Whether listening TCP sockets may be opened.
    pub allow_listen: bool,
    /// Whether datagrams, and TCP connections allowed by `*`, may go to
    /// loopback, private and other non-public addresses. A proxy on a server
    /// must not allow this, or it lets anyone reach the server's own network.
    pub allow_private: bool,
    /// The web origins that may use the proxy, like `https://example.com`.
    /// `*` allows any. A client that sends no `Origin` header is not a web
    /// page, and is always allowed.
    pub origins: Vec<String>,
    /// The addresses other machines can reach this proxy's datagram sockets
    /// at. If empty, the local address that routes to the internet is used.
    pub advertise: Vec<IpAddr>,
    /// The local address every datagram and listening socket is bound to.
    /// If unset, the unspecified address of the family the client asked for.
    pub bind_address: Option<IpAddr>,
    /// The local ports datagram and listening sockets may be bound to.
    pub ports: RangeInclusive<u16>,
    /// A header that holds the client's address, set by a reverse proxy in
    /// front of this one, like `X-Forwarded-For`. Only set this if clients
    /// cannot reach the proxy without going through that reverse proxy.
    pub client_address_header: Option<String>,
    /// How many WebSockets one client address may have open at once.
    pub max_per_client: usize,
    /// How many WebSockets may be open at once in total.
    pub max_connections: usize,
    /// How many bytes per second each datagram socket may send.
    pub datagram_rate: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            allow_tcp: vec![],
            allow_udp: false,
            allow_listen: false,
            allow_private: false,
            origins: vec![],
            advertise: vec![],
            bind_address: None,
            ports: 1024..=65535,
            client_address_header: None,
            max_per_client: 16,
            max_connections: 1024,
            datagram_rate: 256 * 1024,
        }
    }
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

    /// Whether a TCP connection may be made to `host:port`, and if so,
    /// whether the addresses it resolves to must be public.
    fn tcp_allowed(&self, host: &str, port: u16) -> Option<bool> {
        let target = format!("{host}:{port}");
        if self
            .allow_tcp
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&target))
        {
            Some(false)
        } else if self.allow_tcp.iter().any(|allowed| allowed == "*") {
            Some(!self.allow_private)
        } else {
            None
        }
    }

    fn destination_allowed(&self, address: SocketAddr) -> bool {
        address.port() != 0 && (self.allow_private || is_public(address.ip()))
    }

    fn client_address(&self, request: &Request, peer: IpAddr) -> Option<IpAddr> {
        let Some(header) = &self.client_address_header else {
            return Some(peer);
        };
        // NOTE: A reverse proxy appends the address it saw to any that the
        // client sent itself, so only the last one can be trusted.
        let value = request.headers().get(header)?.to_str().ok()?;
        value.rsplit(',').next()?.trim().parse().ok()
    }
}

/// Whether `ip` is an address on the public internet, as opposed to this
/// machine, a private network, or a range that is not routed.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_multicast()
                || a == 0
                // Shared address space (carrier-grade NAT).
                || (a == 100 && (b & 0xc0) == 64)
                // IETF protocol assignments.
                || (a == 192 && b == 0 && c == 0)
                // Benchmarking.
                || (a == 198 && (b & 0xfe) == 18)
                // Reserved.
                || a >= 240)
        }
        IpAddr::V6(ip) => {
            if let Some(ip) = ip.to_ipv4_mapped() {
                return is_public(IpAddr::V4(ip));
            }
            let first = ip.segments()[0];
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                // Unique local.
                || (first & 0xfe00) == 0xfc00
                // Link local.
                || (first & 0xffc0) == 0xfe80
                // Documentation.
                || (first == 0x2001 && ip.segments()[1] == 0x0db8)
                // IPv4-compatible and other addresses in ::/8.
                || (first & 0xff00) == 0
                || ip == Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0))
        }
    }
}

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

/// The WebSockets that are open, in total and by client address.
#[derive(Default)]
struct Open {
    total: AtomicUsize,
    by_client: Mutex<HashMap<IpAddr, usize>>,
}

/// One client's place in [`Open`], given back when dropped.
struct Slot(Arc<Open>, IpAddr);

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut by_client) = self.0.by_client.lock()
            && let Some(count) = by_client.get_mut(&self.1)
        {
            *count -= 1;
            if *count == 0 {
                by_client.remove(&self.1);
            }
        }
    }
}

/// Counts a connection in [`Open::total`] until dropped.
struct Counted(Arc<Open>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.total.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Accepts connections on `listener` until it fails.
pub async fn serve(listener: TcpListener, config: Arc<Config>) {
    let open = Arc::new(Open::default());
    loop {
        let Ok((stream, from)) = listener.accept().await else {
            return;
        };
        if open.total.fetch_add(1, Ordering::Relaxed) >= config.max_connections {
            open.total.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let counted = Counted(open.clone());
        let config = config.clone();
        tokio::spawn(async move {
            if let Err(error) = handle(stream, from.ip(), &config, &counted.0).await {
                tracing::debug!("Connection from {from} ended: {error}");
            }
            drop(counted);
        });
    }
}

#[expect(
    clippy::result_large_err,
    reason = "the callback's signature is tungstenite's"
)]
async fn handle(
    stream: TcpStream,
    peer: IpAddr,
    config: &Config,
    open: &Arc<Open>,
) -> anyhow::Result<()> {
    let mut route = None;
    let mut slot = None;
    let callback = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let refuse = |status: u16, reason: &str| {
            let mut response = ErrorResponse::new(Some(reason.to_string()));
            *response.status_mut() = status.try_into().expect("a valid status");
            Err(response)
        };
        let origin = request
            .headers()
            .get("Origin")
            .and_then(|origin| origin.to_str().ok());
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
            Some(Route::Tcp { ref host, port, .. }) if config.tcp_allowed(host, port).is_none() => {
                return refuse(403, "This host is not allowed");
            }
            None => return refuse(404, "Unknown path"),
            route => route,
        };
        let Some(client) = config.client_address(request, peer) else {
            return refuse(400, "The client's address is missing");
        };
        let mut by_client = open.by_client.lock().expect("no panics while locked");
        let count = by_client.entry(client).or_default();
        if *count >= config.max_per_client {
            return refuse(429, "Too many sockets are open");
        }
        *count += 1;
        slot = Some(Slot(open.clone(), client));
        Ok(response)
    };
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_SIZE))
        .max_frame_size(Some(MAX_MESSAGE_SIZE));
    let ws = timeout(
        HANDSHAKE_TIMEOUT,
        tokio_tungstenite::accept_hdr_async_with_config(stream, callback, Some(ws_config)),
    )
    .await??;
    let _slot = slot;

    match route.expect("a route was chosen during the handshake") {
        Route::Tcp { host, port, tls } => {
            let public_only = config.tcp_allowed(&host, port) == Some(true);
            let stream = timeout(CONNECT_TIMEOUT, connect(&host, port, public_only)).await??;
            if tls {
                let name = host.clone().try_into()?;
                let stream =
                    timeout(CONNECT_TIMEOUT, tls_connector()?.connect(name, stream)).await??;
                forward_stream(ws, stream).await
            } else {
                forward_stream(ws, stream).await
            }
        }
        Route::Udp => datagram_socket(ws, config).await,
        Route::Listen => listening_socket(ws, config).await,
    }
}

/// Connects to the first address of `host` that accepts, skipping those
/// that are not public if `public_only` is set.
async fn connect(host: &str, port: u16, public_only: bool) -> io::Result<TcpStream> {
    let mut last_error = None;
    for address in tokio::net::lookup_host((host, port)).await? {
        if public_only && !is_public(address.ip()) {
            continue;
        }
        match TcpStream::connect(address).await {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "The host has no allowed address")
    }))
}

/// The TLS client, which checks certificates with the platform's verifier.
fn tls_connector() -> anyhow::Result<TlsConnector> {
    static CONNECTOR: OnceLock<Result<TlsConnector, String>> = OnceLock::new();
    let connector = CONNECTOR.get_or_init(|| {
        use rustls_platform_verifier::BuilderVerifierExt;
        use tokio_rustls::rustls::{ClientConfig, crypto};
        let provider = Arc::new(crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|builder| builder.with_platform_verifier())
            .map_err(|error| error.to_string())?
            .with_no_client_auth();
        Ok(TlsConnector::from(Arc::new(config)))
    });
    connector.clone().map_err(anyhow::Error::msg)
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

/// Binds a socket with `bind` to the address and port `config` allows for
/// the client's `requested` address. Port 0 asks for any allowed port.
async fn bind_allowed<T, F>(
    config: &Config,
    requested: SocketAddr,
    bind: impl Fn(SocketAddr) -> F,
) -> io::Result<T>
where
    F: Future<Output = io::Result<T>>,
{
    let ip = config.bind_address.unwrap_or(match requested {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    });
    let (first, last) = (*config.ports.start(), *config.ports.end());
    if requested.port() != 0 {
        if !config.ports.contains(&requested.port()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "This port is not allowed",
            ));
        }
        return bind(SocketAddr::new(ip, requested.port())).await;
    }
    if (first, last) == (1024, 65535) {
        // The system's own choice is always in this range.
        return bind(SocketAddr::new(ip, 0)).await;
    }
    // Try the allowed ports from a random one onwards.
    let count = u32::from(last - first) + 1;
    let start = (RandomState::new().hash_one(Instant::now()) % u64::from(count)) as u32;
    let mut last_error = io::Error::new(io::ErrorKind::AddrInUse, "No allowed port is free");
    for offset in 0..count.min(64) {
        let port = first + ((start + offset) % count) as u16;
        match bind(SocketAddr::new(ip, port)).await {
            Ok(socket) => return Ok(socket),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// Waits for the client's Bind message and binds what it asks for, or tells
/// the client why it could not.
async fn bind_requested<T, F>(
    ws_write: &mut futures::stream::SplitSink<WebSocketStream<TcpStream>, Message>,
    ws_read: &mut futures::stream::SplitStream<WebSocketStream<TcpStream>>,
    config: &Config,
    bind: impl Fn(SocketAddr) -> F,
) -> anyhow::Result<Option<T>>
where
    F: Future<Output = io::Result<T>>,
{
    loop {
        let Some(message) = ws_read.next().await else {
            return Ok(None);
        };
        let Message::Binary(data) = message? else {
            continue;
        };
        let requested = match data.split_first() {
            Some((&BIND, rest)) => take_address(rest).map(|(address, _)| address),
            _ => None,
        };
        let bound = match requested {
            Some(address) => bind_allowed(config, address, &bind)
                .await
                .map_err(|e| e.to_string()),
            None => Err("Expected a bind message".to_string()),
        };
        return match bound {
            Ok(socket) => Ok(Some(socket)),
            Err(error) => {
                let mut message = vec![ERROR];
                message.extend_from_slice(error.as_bytes());
                ws_write.send(Message::Binary(message.into())).await?;
                Ok(None)
            }
        };
    }
}

/// Returns the local address that packets to the internet are sent from.
fn route_address() -> Option<IpAddr> {
    // NOTE: Connecting a UDP socket doesn't send anything, it only selects the route.
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect("192.0.2.1:9").ok()?;
    Some(probe.local_addr().ok()?.ip())
}

/// How much a datagram socket may still send, refilled over time.
struct Allowance {
    rate: f64,
    bytes: f64,
    updated: Instant,
}

impl Allowance {
    fn new(rate: u32) -> Self {
        Self {
            rate: f64::from(rate),
            bytes: f64::from(rate),
            updated: Instant::now(),
        }
    }

    /// Takes `cost` bytes if there are that many left.
    fn take(&mut self, cost: usize) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.updated).as_secs_f64();
        self.bytes = (self.bytes + elapsed * self.rate).min(self.rate);
        self.updated = now;
        let cost = cost as f64;
        if self.bytes < cost {
            return false;
        }
        self.bytes -= cost;
        true
    }
}

async fn datagram_socket(ws: WebSocketStream<TcpStream>, config: &Config) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws.split();
    let Some(socket) = bind_requested(&mut ws_write, &mut ws_read, config, UdpSocket::bind).await?
    else {
        return Ok(());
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

    let mut allowance = Allowance::new(config.datagram_rate);
    let mut buffer = vec![0; 65536];
    loop {
        tokio::select! {
            message = ws_read.next() => {
                let data = match message {
                    Some(Ok(Message::Binary(data))) => data,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                match data.split_first() {
                    Some((&DATAGRAM, rest)) => {
                        if let Some((to, payload)) = take_address(rest)
                            && config.destination_allowed(to)
                            && allowance.take(payload.len() + DATAGRAM_OVERHEAD as usize)
                        {
                            // An error here only concerns this datagram.
                            let _ = socket.send_to(payload, to).await;
                        }
                    }
                    // A host name is at most 253 bytes.
                    Some((&RESOLVE, rest)) if (2..=255).contains(&rest.len()) => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let host = String::from_utf8_lossy(&rest[2..]).into_owned();
                        let mut answer = vec![RESOLVE];
                        // The socket is IPv4 unless it was bound to an IPv6 address.
                        let found = timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host.as_str(), port)))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .and_then(|mut found| {
                                found.find(|address| {
                                    address.is_ipv4() == local.is_ipv4()
                                        && config.destination_allowed(*address)
                                })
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

async fn listening_socket(ws: WebSocketStream<TcpStream>, config: &Config) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws.split();
    let Some(listener) =
        bind_requested(&mut ws_write, &mut ws_read, config, TcpListener::bind).await?
    else {
        return Ok(());
    };
    let mut bound = vec![BIND];
    put_address(&mut bound, listener.local_addr()?);
    ws_write.send(Message::Binary(bound.into())).await?;

    let mut listening = false;
    let mut next_id = 0u32;
    // What is to be written to each connection. Dropping one closes the
    // connection's writing half.
    let mut connections: HashMap<u32, mpsc::Sender<Vec<u8>>> = HashMap::new();
    // The tasks that read and write the connections, stopped when this
    // function returns.
    let mut tasks = JoinSet::new();
    let (from_connections, mut reports) = mpsc::channel(ACCEPTED_BACKLOG);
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
                        // A connection that doesn't read what it is sent is closed.
                        if let Some(write) = connections.get(&id)
                            && write.try_send(rest[4..].to_vec()).is_err()
                        {
                            connections.remove(&id);
                            let mut message = vec![CLOSED];
                            message.extend_from_slice(&id.to_be_bytes());
                            ws_write.send(Message::Binary(message.into())).await?;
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
                if connections.len() >= MAX_ACCEPTED {
                    continue;
                }
                while connections.contains_key(&next_id) {
                    next_id = next_id.wrapping_add(1);
                }
                let id = next_id;
                next_id = next_id.wrapping_add(1);
                let mut message = vec![ACCEPTED];
                message.extend_from_slice(&id.to_be_bytes());
                put_address(&mut message, stream.local_addr()?);
                put_address(&mut message, remote);
                ws_write.send(Message::Binary(message.into())).await?;

                let (mut read, mut write) = stream.into_split();
                let (to_connection, mut for_connection) = mpsc::channel::<Vec<u8>>(ACCEPTED_BACKLOG);
                connections.insert(id, to_connection);
                tasks.spawn(async move {
                    while let Some(data) = for_connection.recv().await {
                        if write.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    let _ = write.shutdown().await;
                });
                let reports = from_connections.clone();
                tasks.spawn(async move {
                    let mut buffer = vec![0; 65536];
                    loop {
                        match read.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(len) => {
                                let data = buffer[..len].to_vec();
                                if reports.send(FromConnection::Data(id, data)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    let _ = reports.send(FromConnection::Closed(id)).await;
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
            // Finished tasks are only removed from the set.
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
    let _ = ws_write.close().await;
    Ok(())
}
