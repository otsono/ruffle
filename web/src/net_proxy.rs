//! Datagram and listening sockets through a WebSocket proxy, for the sockets
//! a browser does not have.
//!
//! The messages are those of the proxy in `tools/net-proxy`: every WebSocket
//! message is binary and starts with a type byte, and an address is a length
//! byte (4 or 16), the address, and the port in big-endian.
//!
//! Datagrams between two browsers on the same proxy go over a direct link
//! once it is open, see [crate::direct_link].

use crate::direct_link::{DirectLink, LinkEvent};
use async_channel::{Receiver, Sender};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use gloo_net::websocket::{Message, futures::WebSocket};
use ruffle_core::backend::navigator::{AcceptedSocket, DatagramEvent};
use ruffle_core::socket::{DatagramHandle, ServerHandle, SocketAction, SocketHandle};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use wasm_bindgen_futures::spawn_local;

const BIND: u8 = 0x01;
const RESOLVE: u8 = 0x02;
const DATAGRAM: u8 = 0x03;
const LISTEN: u8 = 0x04;
const ACCEPTED: u8 = 0x05;
const DATA: u8 = 0x06;
const CLOSED: u8 = 0x07;
const PEER: u8 = 0x10;
const SIGNAL: u8 = 0x11;

type WsWrite = SplitSink<WebSocket, Message>;
type WsRead = SplitStream<WebSocket>;

fn put_address(out: &mut Vec<u8>, address: SocketAddr) {
    match address.ip() {
        IpAddr::V4(ip) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            out.push(16);
            out.extend_from_slice(&ip.octets());
        }
    }
    out.extend_from_slice(&address.port().to_be_bytes());
}

/// Reads an address from the start of `data`, returning it and the rest.
fn take_address(data: &[u8]) -> Option<(SocketAddr, &[u8])> {
    let (&len, data) = data.split_first()?;
    let len = usize::from(len);
    if data.len() < len + 2 {
        return None;
    }
    let ip = match len {
        4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&data[..4]).ok()?)),
        16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&data[..16]).ok()?)),
        _ => return None,
    };
    let port = u16::from_be_bytes([data[len], data[len + 1]]);
    Some((SocketAddr::new(ip, port), &data[len + 2..]))
}

/// Waits for the next binary message, which must start with `kind`.
async fn expect(ws_read: &mut WsRead, kind: u8) -> Option<Vec<u8>> {
    loop {
        match ws_read.next().await? {
            Ok(Message::Bytes(data)) if data.first() == Some(&kind) => return Some(data),
            Ok(Message::Bytes(_)) | Err(_) => return None,
            Ok(Message::Text(_)) => {}
        }
    }
}

/// Opens a WebSocket to `url` and asks the proxy to bind a socket to
/// `address`. Returns the WebSocket, the bound address, and the addresses
/// other machines can reach the socket at.
async fn bind(
    url: &str,
    address: SocketAddr,
) -> Option<(WsWrite, WsRead, SocketAddr, Vec<SocketAddr>)> {
    let ws = WebSocket::open(url)
        .inspect_err(|e| tracing::error!("Failed to create WebSocket, reason {:?}", e))
        .ok()?;
    let (mut ws_write, mut ws_read) = ws.split();
    let mut message = vec![BIND];
    put_address(&mut message, address);
    ws_write.send(Message::Bytes(message)).await.ok()?;
    let bound = expect(&mut ws_read, BIND).await?;
    let (local, mut rest) = take_address(&bound[1..])?;
    let mut reachable = vec![];
    while let Some((address, after)) = take_address(rest) {
        reachable.push(address);
        rest = after;
    }
    Some((ws_write, ws_read, local, reachable))
}

/// Asks the proxy for an address of `host`.
async fn resolve(
    ws_write: &mut WsWrite,
    ws_read: &mut WsRead,
    host: &str,
    port: u16,
) -> Option<SocketAddr> {
    let mut message = vec![RESOLVE];
    message.extend_from_slice(&port.to_be_bytes());
    message.extend_from_slice(host.as_bytes());
    ws_write.send(Message::Bytes(message)).await.ok()?;
    let resolved = expect(ws_read, RESOLVE).await?;
    take_address(&resolved[1..]).map(|(address, _)| address)
}

/// What the tasks and links of a datagram socket report to its loop.
enum DatagramReport {
    /// A message from the proxy, or `None` once it closed the WebSocket.
    FromProxy(Option<Vec<u8>>),
    /// A datagram the movie sends, or `None` once it closed the socket.
    FromMovie(Option<(SocketAddr, Vec<u8>)>),
    Link(u16, LinkEvent),
}

/// How many sockets may have signalling waiting for their Peer message, and
/// how much each.
const MAX_EARLY_SIGNALS: usize = 16;

/// Forwards datagrams between the proxy and the player until either one
/// stops. `deliver` returns `false` once the player stopped listening.
///
/// When the proxy says that the far end is another socket of the proxy, a
/// direct link to it is set up, and its datagrams go over the link once it
/// is open.
async fn forward_datagrams(
    mut ws_write: WsWrite,
    mut ws_read: WsRead,
    outgoing: Receiver<(SocketAddr, Vec<u8>)>,
    ice_servers: Vec<String>,
    mut deliver: impl FnMut(SocketAddr, Vec<u8>) -> bool,
) {
    let (reports, incoming_reports) = async_channel::unbounded();
    let from_proxy = reports.clone();
    spawn_local(async move {
        while let Some(message) = ws_read.next().await {
            match message {
                Ok(Message::Bytes(data)) => {
                    if from_proxy
                        .send(DatagramReport::FromProxy(Some(data)))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Message::Text(_)) => {}
                Err(_) => break,
            }
        }
        let _ = from_proxy.send(DatagramReport::FromProxy(None)).await;
    });
    let from_movie = reports.clone();
    spawn_local(async move {
        while let Ok(datagram) = outgoing.recv().await {
            if from_movie
                .send(DatagramReport::FromMovie(Some(datagram)))
                .await
                .is_err()
            {
                return;
            }
        }
        let _ = from_movie.send(DatagramReport::FromMovie(None)).await;
    });
    let (link_events, incoming_link_events) = async_channel::unbounded();
    let from_links = reports;
    spawn_local(async move {
        while let Ok((port, event)) = incoming_link_events.recv().await {
            if from_links
                .send(DatagramReport::Link(port, event))
                .await
                .is_err()
            {
                return;
            }
        }
    });

    // The direct links to other sockets of the proxy, by the port of each.
    let mut links: HashMap<u16, DirectLink> = HashMap::new();
    // Signalling that arrived before the proxy said who it is from.
    let mut early_signals: HashMap<u16, Vec<String>> = HashMap::new();

    while let Ok(report) = incoming_reports.recv().await {
        let to_proxy = match report {
            DatagramReport::FromProxy(None) | DatagramReport::FromMovie(None) => break,
            DatagramReport::FromMovie(Some((to, payload))) => {
                let direct = links.get(&to.port()).filter(|link| link.address == to);
                if direct.is_some_and(|link| link.send(&payload)) {
                    continue;
                }
                let mut message = vec![DATAGRAM];
                put_address(&mut message, to);
                message.extend_from_slice(&payload);
                message
            }
            DatagramReport::FromProxy(Some(data)) => {
                match data.split_first() {
                    Some((&DATAGRAM, rest)) => {
                        if let Some((from, payload)) = take_address(rest)
                            && !deliver(from, payload.to_vec())
                        {
                            break;
                        }
                    }
                    Some((&PEER, rest)) => {
                        if let Some((address, role)) = take_address(rest)
                            && !links.contains_key(&address.port())
                            && let Some(link) = DirectLink::start(
                                address,
                                role.first() == Some(&1),
                                &ice_servers,
                                &link_events,
                            )
                        {
                            for signal in early_signals.remove(&address.port()).unwrap_or_default()
                            {
                                link.signal(signal);
                            }
                            links.insert(address.port(), link);
                        }
                    }
                    Some((&SIGNAL, rest)) if rest.len() >= 2 => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let signal = String::from_utf8_lossy(&rest[2..]).into_owned();
                        match links.get(&port) {
                            Some(link) => link.signal(signal),
                            None => {
                                if early_signals.len() < MAX_EARLY_SIGNALS
                                    || early_signals.contains_key(&port)
                                {
                                    let waiting = early_signals.entry(port).or_default();
                                    if waiting.len() < MAX_EARLY_SIGNALS {
                                        waiting.push(signal);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            DatagramReport::Link(port, event) => {
                let Some(link) = links.get_mut(&port) else {
                    continue;
                };
                match event {
                    LinkEvent::Signal(signal) => {
                        let mut message = vec![SIGNAL];
                        message.extend_from_slice(&port.to_be_bytes());
                        message.extend_from_slice(signal.as_bytes());
                        message
                    }
                    LinkEvent::Channel(channel) => {
                        link.set_channel(channel);
                        continue;
                    }
                    LinkEvent::Open => {
                        link.set_open();
                        continue;
                    }
                    LinkEvent::Message(data) => {
                        if !deliver(link.address, data) {
                            break;
                        }
                        continue;
                    }
                    LinkEvent::Closed => {
                        // Datagrams to this address go through the proxy again.
                        links.remove(&port);
                        continue;
                    }
                }
            }
        };
        if ws_write.send(Message::Bytes(to_proxy)).await.is_err() {
            break;
        }
    }
    let _ = ws_write.close().await;
}

/// Opens a datagram socket for communicating with `host`, as
/// [ruffle_core::backend::navigator::NavigatorBackend::open_datagram_socket]
/// does.
pub async fn open_datagram_socket(
    url: String,
    host: String,
    port: u16,
    ice_servers: Vec<String>,
    outgoing: Receiver<(SocketAddr, Vec<u8>)>,
    events: Sender<DatagramEvent>,
) {
    let any = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    let opened = async {
        let (mut ws_write, mut ws_read, _, reachable) = bind(&url, any).await?;
        let remote = resolve(&mut ws_write, &mut ws_read, &host, port).await?;
        Some((ws_write, ws_read, remote, reachable))
    };
    let Some((ws_write, ws_read, remote, local)) = opened.await else {
        tracing::warn!("Failed to open a datagram socket on {}", url);
        let _ = events.send(DatagramEvent::Failed).await;
        return;
    };
    if events
        .send(DatagramEvent::Opened { remote, local })
        .await
        .is_err()
    {
        return;
    }
    forward_datagrams(ws_write, ws_read, outgoing, ice_servers, |from, data| {
        events
            .try_send(DatagramEvent::Received { from, data })
            .is_ok()
    })
    .await;
}

/// Binds a datagram socket, as
/// [ruffle_core::backend::navigator::NavigatorBackend::bind_datagram_socket]
/// does when binding asynchronously.
pub async fn bind_datagram_socket(
    url: String,
    address: SocketAddr,
    handle: DatagramHandle,
    ice_servers: Vec<String>,
    outgoing: Receiver<(SocketAddr, Vec<u8>)>,
    sender: Sender<SocketAction>,
) {
    let Some((ws_write, ws_read, local, _)) = bind(&url, address).await else {
        tracing::warn!("Failed to bind a datagram socket on {}", url);
        let _ = sender.try_send(SocketAction::DatagramBound(handle, None));
        return;
    };
    if sender
        .try_send(SocketAction::DatagramBound(handle, Some(local)))
        .is_err()
    {
        return;
    }
    forward_datagrams(ws_write, ws_read, outgoing, ice_servers, |from, data| {
        sender
            .try_send(SocketAction::Datagram(handle, from, data))
            .is_ok()
    })
    .await;
}

/// What the tasks of a listening socket report to its main loop.
enum Report {
    /// A message from the proxy, or `None` once it closed the WebSocket.
    FromProxy(Option<Vec<u8>>),
    /// The movie started listening, or closed the socket.
    Start(bool),
    /// The player gave a connection a handle.
    Attached(u32, SocketHandle),
    /// Data the movie wrote to a connection, or `None` if it closed it.
    FromMovie(u32, Option<Vec<u8>>),
}

/// A connection accepted by a listening socket of the proxy.
#[derive(Default)]
struct Connection {
    /// The player's handle for it, once it gave one.
    socket: Option<SocketHandle>,
    /// What arrived before it had a handle.
    pending: Vec<Vec<u8>>,
    /// Whether the proxy closed it before it had a handle.
    closed: bool,
}

/// Binds a listening socket, as
/// [ruffle_core::backend::navigator::NavigatorBackend::bind_server_socket]
/// does when binding asynchronously.
pub async fn bind_server_socket(
    url: String,
    address: SocketAddr,
    handle: ServerHandle,
    start: Receiver<i32>,
    sender: Sender<SocketAction>,
) {
    let Some((mut ws_write, mut ws_read, local, _)) = bind(&url, address).await else {
        tracing::warn!("Failed to bind a listening socket on {}", url);
        let _ = sender.try_send(SocketAction::ServerBound(handle, None));
        return;
    };
    if sender
        .try_send(SocketAction::ServerBound(handle, Some(local)))
        .is_err()
    {
        return;
    }

    let (reports, incoming_reports) = async_channel::unbounded();
    let from_proxy = reports.clone();
    spawn_local(async move {
        while let Some(message) = ws_read.next().await {
            match message {
                Ok(Message::Bytes(data)) => {
                    if from_proxy
                        .send(Report::FromProxy(Some(data)))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Message::Text(_)) => {}
                Err(_) => break,
            }
        }
        let _ = from_proxy.send(Report::FromProxy(None)).await;
    });
    let from_start = reports.clone();
    spawn_local(async move {
        // NOTE: The proxy picks the backlog itself.
        while start.recv().await.is_ok() {
            if from_start.send(Report::Start(true)).await.is_err() {
                return;
            }
        }
        let _ = from_start.send(Report::Start(false)).await;
    });

    let mut connections: HashMap<u32, Connection> = HashMap::new();
    // Whether the movie closed the socket. Its connections stay open, so the
    // WebSocket does too until the last one is closed, but no more are taken.
    let mut closed = false;
    while let Ok(report) = incoming_reports.recv().await {
        let message = match report {
            Report::Start(true) => vec![LISTEN],
            Report::Start(false) => {
                closed = true;
                if connections.is_empty() {
                    break;
                }
                continue;
            }
            Report::FromProxy(None) => break,
            Report::Attached(id, socket) => {
                let Some(connection) = connections.get_mut(&id) else {
                    continue;
                };
                connection.socket = Some(socket);
                for data in connection.pending.drain(..) {
                    let _ = sender.try_send(SocketAction::Data(socket, data));
                }
                if connection.closed {
                    let _ = sender.try_send(SocketAction::Close(socket));
                    connections.remove(&id);
                }
                if closed && connections.is_empty() {
                    break;
                }
                continue;
            }
            Report::FromMovie(id, data) => {
                if !connections.contains_key(&id) {
                    continue;
                }
                let mut message = vec![if data.is_some() { DATA } else { CLOSED }];
                message.extend_from_slice(&id.to_be_bytes());
                match data {
                    Some(data) => message.extend_from_slice(&data),
                    None => {
                        connections.remove(&id);
                    }
                }
                message
            }
            Report::FromProxy(Some(data)) => {
                let Some(id) = data
                    .get(1..5)
                    .and_then(|id| <[u8; 4]>::try_from(id).ok())
                    .map(u32::from_be_bytes)
                else {
                    continue;
                };
                match data[0] {
                    ACCEPTED if closed => {
                        let mut message = vec![CLOSED];
                        message.extend_from_slice(&id.to_be_bytes());
                        message
                    }
                    ACCEPTED => {
                        let addresses = take_address(&data[5..])
                            .and_then(|(local, rest)| Some((local, take_address(rest)?.0)));
                        let Some((local, remote)) = addresses else {
                            continue;
                        };
                        let (outgoing, from_movie) = async_channel::unbounded();
                        let (attach, attached) = async_channel::bounded(1);
                        connections.insert(id, Connection::default());
                        let accepted = AcceptedSocket {
                            local,
                            remote,
                            outgoing,
                            attach,
                        };
                        if sender
                            .try_send(SocketAction::Accepted(handle, accepted))
                            .is_err()
                        {
                            break;
                        }
                        let reports = reports.clone();
                        spawn_local(async move {
                            // The player gives the connection a handle once it made a
                            // `Socket` for it.
                            let Ok(socket) = attached.recv().await else {
                                let _ = reports.send(Report::FromMovie(id, None)).await;
                                return;
                            };
                            if reports.send(Report::Attached(id, socket)).await.is_err() {
                                return;
                            }
                            while let Ok(data) = from_movie.recv().await {
                                if reports
                                    .send(Report::FromMovie(id, Some(data)))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            let _ = reports.send(Report::FromMovie(id, None)).await;
                        });
                        continue;
                    }
                    DATA => {
                        if let Some(connection) = connections.get_mut(&id) {
                            match connection.socket {
                                Some(socket) => {
                                    let data = data[5..].to_vec();
                                    let _ = sender.try_send(SocketAction::Data(socket, data));
                                }
                                None => connection.pending.push(data[5..].to_vec()),
                            }
                        }
                        continue;
                    }
                    CLOSED => {
                        if let Some(connection) = connections.get_mut(&id) {
                            match connection.socket {
                                Some(socket) => {
                                    let _ = sender.try_send(SocketAction::Close(socket));
                                    connections.remove(&id);
                                }
                                None => connection.closed = true,
                            }
                        }
                        if closed && connections.is_empty() {
                            break;
                        }
                        continue;
                    }
                    _ => continue,
                }
            }
        };
        if ws_write.send(Message::Bytes(message)).await.is_err()
            || (closed && connections.is_empty())
        {
            break;
        }
    }
    let _ = ws_write.close().await;
}
