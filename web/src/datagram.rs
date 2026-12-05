//! Datagram sockets on the web.
//!
//! A browser cannot open a UDP socket, so a datagram socket is a WebSocket to
//! a proxy that has one (see `tools/net-proxy`). When the far end of a
//! conversation turns out to be another socket of the same proxy, the two
//! browsers open a WebRTC data channel and send each other's datagrams over
//! it directly, with the proxy only carrying the signalling.

use async_channel::{Receiver, Sender};
use futures_util::{SinkExt, StreamExt};
use gloo_net::websocket::{Message, futures::WebSocket};
use js_sys::{Array, JSON, Object, Reflect, Uint8Array};
use ruffle_core::backend::navigator::{AcceptedSocket, DatagramEvent};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    MessageEvent, RtcConfiguration, RtcDataChannel, RtcDataChannelEvent, RtcDataChannelInit,
    RtcDataChannelState, RtcDataChannelType, RtcIceCandidateInit, RtcIceServer, RtcPeerConnection,
    RtcPeerConnectionIceEvent, RtcSdpType, RtcSessionDescriptionInit,
};

// The messages of the proxy. Each starts with one of these bytes.
const BIND: u8 = 0x01;
const RESOLVE: u8 = 0x02;
const DATAGRAM: u8 = 0x03;
const LISTEN: u8 = 0x04;
const ACCEPTED: u8 = 0x05;
const DATA: u8 = 0x06;
const CLOSED: u8 = 0x07;
const PEER: u8 = 0x10;
const SIGNAL: u8 = 0x11;

/// Writes an address: its length (4 or 16), the address, and the port.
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

/// What happens on a direct link, as its callbacks report it.
enum LinkEvent {
    /// Signalling data to send to the far end through the proxy.
    Signal(String),
    Open(RtcDataChannel),
    Message(Vec<u8>),
    Closed,
}

/// What the tasks and callbacks of a datagram socket report to its loop.
enum Report {
    FromProxy(Option<Vec<u8>>),
    /// A datagram the movie sends, or `None` if it closed the socket.
    FromMovie(Option<(SocketAddr, Vec<u8>)>),
    Link(u16, LinkEvent),
}

/// A direct link to another socket of the proxy, or one being set up.
struct Link {
    address: SocketAddr,
    connection: RtcPeerConnection,
    channel: Option<RtcDataChannel>,
    /// The channel this end created, whose callbacks are in `_callbacks`.
    created_channel: Option<RtcDataChannel>,
    /// Signalling data from the far end, for the task that sets up the link.
    signals: Sender<String>,
    /// The callbacks of the connection and its channel.
    _callbacks: Vec<Box<dyn std::any::Any>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        // The callbacks are about to be dropped, and must not be called again.
        for channel in self.channel.iter().chain(&self.created_channel) {
            channel.set_onopen(None);
            channel.set_onmessage(None);
            channel.set_onclose(None);
        }
        self.connection.set_onicecandidate(None);
        self.connection.set_ondatachannel(None);
        self.connection.close();
    }
}

fn set(object: &Object, key: &str, value: &JsValue) {
    let _ = Reflect::set(object, &key.into(), value);
}

fn get_string(object: &JsValue, key: &str) -> Option<String> {
    Reflect::get(object, &key.into()).ok()?.as_string()
}

/// Watches a data channel, reporting what happens on it.
fn watch_channel(
    channel: &RtcDataChannel,
    port: u16,
    reports: &Sender<Report>,
) -> Vec<Box<dyn std::any::Any>> {
    channel.set_binary_type(RtcDataChannelType::Arraybuffer);

    let on_open = {
        let reports = reports.clone();
        let channel = channel.clone();
        Closure::<dyn FnMut()>::new(move || {
            let event = LinkEvent::Open(channel.clone());
            let _ = reports.try_send(Report::Link(port, event));
        })
    };
    channel.set_onopen(Some(on_open.as_ref().unchecked_ref()));

    let on_message = {
        let reports = reports.clone();
        Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = Uint8Array::new(&event.data()).to_vec();
            let _ = reports.try_send(Report::Link(port, LinkEvent::Message(data)));
        })
    };
    channel.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

    let on_close = {
        let reports = reports.clone();
        Closure::<dyn FnMut()>::new(move || {
            let _ = reports.try_send(Report::Link(port, LinkEvent::Closed));
        })
    };
    channel.set_onclose(Some(on_close.as_ref().unchecked_ref()));

    vec![Box::new(on_open), Box::new(on_message), Box::new(on_close)]
}

/// Starts setting up a direct link to the socket of the proxy with `port`.
fn start_link(
    port: u16,
    address: SocketAddr,
    offer: bool,
    ice_servers: &[String],
    reports: &Sender<Report>,
) -> Option<Link> {
    let configuration = RtcConfiguration::new();
    let servers = Array::new();
    for url in ice_servers {
        let server = RtcIceServer::new();
        server.set_urls(&JsValue::from_str(url));
        servers.push(&server);
    }
    configuration.set_ice_servers(&servers);
    let connection = RtcPeerConnection::new_with_configuration(&configuration).ok()?;
    let mut callbacks: Vec<Box<dyn std::any::Any>> = vec![];
    let mut created_channel = None;

    let on_candidate = {
        let reports = reports.clone();
        Closure::<dyn FnMut(RtcPeerConnectionIceEvent)>::new(
            move |event: RtcPeerConnectionIceEvent| {
                let Some(candidate) = event.candidate() else {
                    return;
                };
                let signal = Object::new();
                set(&signal, "candidate", &candidate.candidate().into());
                if let Some(mid) = candidate.sdp_mid() {
                    set(&signal, "sdpMid", &mid.into());
                }
                if let Some(index) = candidate.sdp_m_line_index() {
                    set(&signal, "sdpMLineIndex", &index.into());
                }
                if let Some(text) = JSON::stringify(&signal).ok().and_then(|s| s.as_string()) {
                    let _ = reports.try_send(Report::Link(port, LinkEvent::Signal(text)));
                }
            },
        )
    };
    connection.set_onicecandidate(Some(on_candidate.as_ref().unchecked_ref()));
    callbacks.push(Box::new(on_candidate));

    if offer {
        // NOTE: Datagrams are neither ordered nor sent again, so the channel is not either.
        let init = RtcDataChannelInit::new();
        init.set_ordered(false);
        init.set_max_retransmits(0);
        let channel = connection.create_data_channel_with_data_channel_dict("datagrams", &init);
        callbacks.extend(watch_channel(&channel, port, reports));
        created_channel = Some(channel);
    } else {
        let on_channel = {
            let reports = reports.clone();
            Closure::<dyn FnMut(RtcDataChannelEvent)>::new(move |event: RtcDataChannelEvent| {
                // NOTE: The callbacks have to outlive this one, and there is
                // one channel for each link.
                for callback in watch_channel(&event.channel(), port, &reports) {
                    std::mem::forget(callback);
                }
            })
        };
        connection.set_ondatachannel(Some(on_channel.as_ref().unchecked_ref()));
        callbacks.push(Box::new(on_channel));
    }

    let (signals, incoming_signals) = async_channel::unbounded::<String>();
    {
        let connection = connection.clone();
        let reports = reports.clone();
        spawn_local(async move {
            let describe = |kind: RtcSdpType, sdp: &str| {
                let description = RtcSessionDescriptionInit::new(kind);
                description.set_sdp(sdp);
                description
            };
            let send_description = |kind: &str, sdp: &str| {
                let signal = Object::new();
                set(&signal, "type", &kind.into());
                set(&signal, "sdp", &sdp.into());
                if let Some(text) = JSON::stringify(&signal).ok().and_then(|s| s.as_string()) {
                    let _ = reports.try_send(Report::Link(port, LinkEvent::Signal(text)));
                }
            };

            let setup = async {
                if offer {
                    let offer = JsFuture::from(connection.create_offer()).await.ok()?;
                    let sdp = get_string(&offer, "sdp")?;
                    let local = describe(RtcSdpType::Offer, &sdp);
                    JsFuture::from(connection.set_local_description(&local))
                        .await
                        .ok()?;
                    send_description("offer", &sdp);
                }
                while let Ok(text) = incoming_signals.recv().await {
                    let Ok(signal) = JSON::parse(&text) else {
                        continue;
                    };
                    if let Some(sdp) = get_string(&signal, "sdp") {
                        let is_offer = get_string(&signal, "type").as_deref() == Some("offer");
                        let kind = if is_offer {
                            RtcSdpType::Offer
                        } else {
                            RtcSdpType::Answer
                        };
                        let remote = describe(kind, &sdp);
                        JsFuture::from(connection.set_remote_description(&remote))
                            .await
                            .ok()?;
                        if is_offer {
                            let answer = JsFuture::from(connection.create_answer()).await.ok()?;
                            let sdp = get_string(&answer, "sdp")?;
                            let local = describe(RtcSdpType::Answer, &sdp);
                            JsFuture::from(connection.set_local_description(&local))
                                .await
                                .ok()?;
                            send_description("answer", &sdp);
                        }
                    } else if let Some(candidate) = get_string(&signal, "candidate") {
                        let init = RtcIceCandidateInit::new(&candidate);
                        init.set_sdp_mid(get_string(&signal, "sdpMid").as_deref());
                        let index = Reflect::get(&signal, &"sdpMLineIndex".into())
                            .ok()
                            .and_then(|index| index.as_f64());
                        init.set_sdp_m_line_index(index.map(|index| index as u16));
                        let added = connection
                            .add_ice_candidate_with_opt_rtc_ice_candidate_init(Some(&init));
                        // A candidate that cannot be used is no reason to give up.
                        let _ = JsFuture::from(added).await;
                    }
                }
                Some(())
            };
            if setup.await.is_none() {
                tracing::warn!("Failed to set up a direct link to port {}", port);
                let _ = reports.try_send(Report::Link(port, LinkEvent::Closed));
            }
        });
    }

    Some(Link {
        address,
        connection,
        channel: None,
        created_channel,
        signals,
        _callbacks: callbacks,
    })
}

/// Waits for the next binary message, which has to start with `kind`.
async fn expect(
    ws_read: &mut (impl StreamExt<Item = Result<Message, gloo_net::websocket::WebSocketError>> + Unpin),
    kind: u8,
) -> Option<Vec<u8>> {
    loop {
        match ws_read.next().await? {
            Ok(Message::Bytes(data)) if data.first() == Some(&kind) => return Some(data),
            Ok(Message::Bytes(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Runs a datagram socket on the proxy at `ws`, bound to `bind`.
///
/// With a host to resolve, [DatagramEvent::Opened] or [DatagramEvent::Failed]
/// is sent before anything else. Without one, [DatagramEvent::Opened] reports
/// the bound address, and nothing is sent if the proxy cannot bind the socket.
pub async fn run_datagram_socket(
    ws: WebSocket,
    bind: SocketAddr,
    resolve: Option<(String, u16)>,
    ice_servers: Vec<String>,
    outgoing: Receiver<(SocketAddr, Vec<u8>)>,
    events: Sender<DatagramEvent>,
) {
    let (mut ws_write, mut ws_read) = ws.split();
    let reports_failure = resolve.is_some();

    let opened = async {
        let mut bind_message = vec![BIND];
        put_address(&mut bind_message, bind);
        ws_write.send(Message::Bytes(bind_message)).await.ok()?;
        let bound = expect(&mut ws_read, BIND).await?;
        let (local, mut rest) = take_address(&bound[1..])?;
        let mut reachable = vec![];
        while let Some((address, after)) = take_address(rest) {
            reachable.push(address);
            rest = after;
        }

        let Some((host, port)) = resolve else {
            let remote = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
            return Some((remote, vec![local]));
        };
        let mut resolve_message = vec![RESOLVE];
        resolve_message.extend_from_slice(&port.to_be_bytes());
        resolve_message.extend_from_slice(host.as_bytes());
        ws_write.send(Message::Bytes(resolve_message)).await.ok()?;
        let resolved = expect(&mut ws_read, RESOLVE).await?;
        let (remote, _) = take_address(&resolved[1..])?;
        Some((remote, reachable))
    };
    let Some((remote, local)) = opened.await else {
        tracing::warn!("Failed to open a datagram socket on the datagram proxy");
        if reports_failure {
            let _ = events.send(DatagramEvent::Failed).await;
        }
        return;
    };
    if events
        .send(DatagramEvent::Opened { remote, local })
        .await
        .is_err()
    {
        return;
    }

    let (reports, incoming_reports) = async_channel::unbounded();
    {
        let reports = reports.clone();
        spawn_local(async move {
            while let Some(message) = ws_read.next().await {
                match message {
                    Ok(Message::Bytes(data)) => {
                        if reports.send(Report::FromProxy(Some(data))).await.is_err() {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = reports.send(Report::FromProxy(None)).await;
        });
    }
    {
        let reports = reports.clone();
        spawn_local(async move {
            while let Ok(datagram) = outgoing.recv().await {
                if reports
                    .send(Report::FromMovie(Some(datagram)))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let _ = reports.send(Report::FromMovie(None)).await;
        });
    }

    // The direct links to other sockets of the proxy, by the port of each.
    let mut links: HashMap<u16, Link> = HashMap::new();
    // Signalling data that arrived before the proxy said who it is from.
    let mut early_signals: HashMap<u16, Vec<String>> = HashMap::new();

    while let Ok(report) = incoming_reports.recv().await {
        let to_proxy = match report {
            Report::FromProxy(None) | Report::FromMovie(None) => break,
            Report::FromMovie(Some((to, payload))) => {
                let direct = links
                    .get(&to.port())
                    .filter(|link| link.address == to)
                    .and_then(|link| link.channel.as_ref())
                    .filter(|channel| channel.ready_state() == RtcDataChannelState::Open);
                if let Some(channel) = direct
                    && channel.send_with_u8_array(&payload).is_ok()
                {
                    continue;
                }
                let mut message = vec![DATAGRAM];
                put_address(&mut message, to);
                message.extend_from_slice(&payload);
                message
            }
            Report::FromProxy(Some(data)) => {
                match data.split_first() {
                    Some((&DATAGRAM, rest)) => {
                        if let Some((from, payload)) = take_address(rest) {
                            let event = DatagramEvent::Received {
                                from,
                                data: payload.to_vec(),
                            };
                            if events.send(event).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some((&PEER, rest)) => {
                        if let Some((address, role)) = take_address(rest)
                            && !links.contains_key(&address.port())
                        {
                            let port = address.port();
                            let offer = role.first() == Some(&1);
                            if let Some(link) =
                                start_link(port, address, offer, &ice_servers, &reports)
                            {
                                for signal in early_signals.remove(&port).unwrap_or_default() {
                                    let _ = link.signals.try_send(signal);
                                }
                                links.insert(port, link);
                            }
                        }
                    }
                    Some((&SIGNAL, rest)) if rest.len() >= 2 => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let signal = String::from_utf8_lossy(&rest[2..]).into_owned();
                        match links.get(&port) {
                            Some(link) => {
                                let _ = link.signals.try_send(signal);
                            }
                            None => early_signals.entry(port).or_default().push(signal),
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Report::Link(port, event) => {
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
                    LinkEvent::Open(channel) => {
                        tracing::info!("Datagrams to {} now go over a direct link", link.address);
                        link.channel = Some(channel);
                        continue;
                    }
                    LinkEvent::Message(data) => {
                        let event = DatagramEvent::Received {
                            from: link.address,
                            data,
                        };
                        if events.send(event).await.is_err() {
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

/// What the tasks of a listening socket report to its loop.
enum ServerReport {
    FromProxy(Option<Vec<u8>>),
    /// The movie started listening, or closed the socket.
    Start(bool),
    /// Data the movie wrote to a connection, or `None` if it closed it.
    FromMovie(u32, Option<Vec<u8>>),
}

/// Runs a listening socket on the proxy at `ws`, bound to `address`.
pub async fn run_server_socket(
    ws: WebSocket,
    address: SocketAddr,
    start: Receiver<i32>,
    connections: Sender<AcceptedSocket>,
) {
    let (mut ws_write, mut ws_read) = ws.split();
    let mut bind_message = vec![BIND];
    put_address(&mut bind_message, address);
    let bound = match ws_write.send(Message::Bytes(bind_message)).await {
        Ok(()) => expect(&mut ws_read, BIND).await,
        Err(_) => None,
    };
    if bound.is_none() {
        tracing::warn!("Failed to bind a listening socket on the server socket proxy");
        return;
    }

    let (reports, incoming_reports) = async_channel::unbounded();
    {
        let reports = reports.clone();
        spawn_local(async move {
            while let Some(message) = ws_read.next().await {
                match message {
                    Ok(Message::Bytes(data)) => {
                        let report = ServerReport::FromProxy(Some(data));
                        if reports.send(report).await.is_err() {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = reports.send(ServerReport::FromProxy(None)).await;
        });
    }
    {
        let reports = reports.clone();
        spawn_local(async move {
            while start.recv().await.is_ok() {
                if reports.send(ServerReport::Start(true)).await.is_err() {
                    return;
                }
            }
            let _ = reports.send(ServerReport::Start(false)).await;
        });
    }

    // The sender of what each connection receives. Dropping one tells the
    // movie that the connection was closed.
    let mut open: HashMap<u32, Sender<Vec<u8>>> = HashMap::new();
    while let Ok(report) = incoming_reports.recv().await {
        let message = match report {
            ServerReport::Start(true) => vec![LISTEN],
            ServerReport::Start(false) | ServerReport::FromProxy(None) => break,
            ServerReport::FromMovie(id, data) => {
                if !open.contains_key(&id) {
                    continue;
                }
                let mut message = vec![if data.is_some() { DATA } else { CLOSED }];
                message.extend_from_slice(&id.to_be_bytes());
                match data {
                    Some(data) => message.extend_from_slice(&data),
                    None => {
                        open.remove(&id);
                    }
                }
                message
            }
            ServerReport::FromProxy(Some(data)) => {
                let id = data
                    .get(1..5)
                    .and_then(|id| <[u8; 4]>::try_from(id).ok())
                    .map(u32::from_be_bytes);
                match (data.first(), id) {
                    (Some(&ACCEPTED), Some(id)) => {
                        let addresses = take_address(&data[5..])
                            .and_then(|(local, rest)| Some((local, take_address(rest)?.0)));
                        let Some((local, remote)) = addresses else {
                            continue;
                        };
                        let (outgoing, from_movie) = async_channel::unbounded();
                        let (to_movie, incoming) = async_channel::unbounded();
                        open.insert(id, to_movie);
                        let accepted = AcceptedSocket {
                            local,
                            remote,
                            outgoing,
                            incoming,
                        };
                        if connections.send(accepted).await.is_err() {
                            break;
                        }
                        let reports = reports.clone();
                        spawn_local(async move {
                            while let Ok(data) = from_movie.recv().await {
                                let report = ServerReport::FromMovie(id, Some(data));
                                if reports.send(report).await.is_err() {
                                    return;
                                }
                            }
                            let _ = reports.send(ServerReport::FromMovie(id, None)).await;
                        });
                    }
                    (Some(&DATA), Some(id)) => {
                        if let Some(to_movie) = open.get(&id) {
                            let _ = to_movie.send(data[5..].to_vec()).await;
                        }
                    }
                    (Some(&CLOSED), Some(id)) => {
                        open.remove(&id);
                    }
                    _ => {}
                }
                continue;
            }
        };
        if ws_write.send(Message::Bytes(message)).await.is_err() {
            break;
        }
    }
    let _ = ws_write.close().await;
}
