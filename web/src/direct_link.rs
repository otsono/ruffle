//! A direct link between two browsers whose datagram sockets are on the same
//! proxy: a WebRTC data channel that carries their datagrams, with the proxy
//! only carrying the signalling to set it up.

use async_channel::Sender;
use js_sys::{Array, JSON, Object, Reflect, Uint8Array};
use std::net::SocketAddr;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    MessageEvent, RtcConfiguration, RtcDataChannel, RtcDataChannelEvent, RtcDataChannelInit,
    RtcDataChannelState, RtcDataChannelType, RtcIceCandidateInit, RtcIceServer, RtcPeerConnection,
    RtcPeerConnectionIceEvent, RtcSdpType, RtcSessionDescriptionInit,
};

/// What happens on a direct link, reported with the port of the far socket.
pub enum LinkEvent {
    /// Signalling data to send to the far end through the proxy.
    Signal(String),
    /// The far end opened the channel (on the end that answers).
    Channel(RtcDataChannel),
    /// The channel is open.
    Open,
    /// A datagram arrived over the channel.
    Message(Vec<u8>),
    /// The link closed, or could not be set up.
    Closed,
}

/// The closures a link has handed to the browser. They must outlive every
/// callback, and are unset before they are dropped.
type Callbacks = Vec<Box<dyn std::any::Any>>;

/// A direct link to another socket of the proxy, or one being set up.
pub struct DirectLink {
    /// The address the far socket has on the proxy.
    pub address: SocketAddr,
    port: u16,
    connection: RtcPeerConnection,
    channel: Option<RtcDataChannel>,
    open: bool,
    /// Signalling data from the far end, for the task that sets up the link.
    signals: Sender<String>,
    events: Sender<(u16, LinkEvent)>,
    callbacks: Callbacks,
}

impl Drop for DirectLink {
    fn drop(&mut self) {
        if let Some(channel) = &self.channel {
            channel.set_onopen(None);
            channel.set_onmessage(None);
            channel.set_onclose(None);
            channel.close();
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

fn stringify(object: &Object) -> Option<String> {
    JSON::stringify(object).ok()?.as_string()
}

/// Reports what happens on `channel`, and returns the callbacks doing it.
fn watch_channel(
    channel: &RtcDataChannel,
    port: u16,
    events: &Sender<(u16, LinkEvent)>,
) -> Callbacks {
    channel.set_binary_type(RtcDataChannelType::Arraybuffer);

    let on_open = {
        let events = events.clone();
        Closure::<dyn FnMut()>::new(move || {
            let _ = events.try_send((port, LinkEvent::Open));
        })
    };
    channel.set_onopen(Some(on_open.as_ref().unchecked_ref()));

    let on_message = {
        let events = events.clone();
        Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = Uint8Array::new(&event.data()).to_vec();
            let _ = events.try_send((port, LinkEvent::Message(data)));
        })
    };
    channel.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

    let on_close = {
        let events = events.clone();
        Closure::<dyn FnMut()>::new(move || {
            let _ = events.try_send((port, LinkEvent::Closed));
        })
    };
    channel.set_onclose(Some(on_close.as_ref().unchecked_ref()));

    vec![Box::new(on_open), Box::new(on_message), Box::new(on_close)]
}

impl DirectLink {
    /// Starts setting up a link to the socket of the proxy at `address`.
    /// The end that offers creates the channel, the other answers.
    pub fn start(
        address: SocketAddr,
        offer: bool,
        ice_servers: &[String],
        events: &Sender<(u16, LinkEvent)>,
    ) -> Option<Self> {
        let port = address.port();
        let configuration = RtcConfiguration::new();
        let servers = Array::new();
        for url in ice_servers {
            let server = RtcIceServer::new();
            server.set_urls(&JsValue::from_str(url));
            servers.push(&server);
        }
        configuration.set_ice_servers(&servers);
        let connection = RtcPeerConnection::new_with_configuration(&configuration).ok()?;
        let mut callbacks: Callbacks = vec![];
        let mut channel = None;

        let on_candidate = {
            let events = events.clone();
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
                    if let Some(text) = stringify(&signal) {
                        let _ = events.try_send((port, LinkEvent::Signal(text)));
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
            let created = connection.create_data_channel_with_data_channel_dict("datagrams", &init);
            callbacks.extend(watch_channel(&created, port, events));
            channel = Some(created);
        } else {
            let on_channel = {
                let events = events.clone();
                Closure::<dyn FnMut(RtcDataChannelEvent)>::new(move |event: RtcDataChannelEvent| {
                    let _ = events.try_send((port, LinkEvent::Channel(event.channel())));
                })
            };
            connection.set_ondatachannel(Some(on_channel.as_ref().unchecked_ref()));
            callbacks.push(Box::new(on_channel));
        }

        let (signals, incoming_signals) = async_channel::unbounded::<String>();
        {
            let connection = connection.clone();
            let events = events.clone();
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
                    if let Some(text) = stringify(&signal) {
                        let _ = events.try_send((port, LinkEvent::Signal(text)));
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
                    // Ends when the link is dropped.
                    while let Ok(text) = incoming_signals.recv().await {
                        let Ok(signal) = JSON::parse(&text) else {
                            continue;
                        };
                        if let Some(sdp) = get_string(&signal, "sdp") {
                            let is_offer = get_string(&signal, "type").as_deref() == Some("offer");
                            // Only the end that answers takes an offer.
                            if is_offer == offer {
                                continue;
                            }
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
                                let answer =
                                    JsFuture::from(connection.create_answer()).await.ok()?;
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
                    let _ = events.try_send((port, LinkEvent::Closed));
                }
            });
        }

        Some(Self {
            address,
            port,
            connection,
            channel,
            open: false,
            signals,
            events: events.clone(),
            callbacks,
        })
    }

    /// Passes on signalling data from the far end.
    pub fn signal(&self, text: String) {
        let _ = self.signals.try_send(text);
    }

    /// Takes the channel the far end opened, on the end that answers.
    pub fn set_channel(&mut self, channel: RtcDataChannel) {
        if self.channel.is_some() {
            return;
        }
        self.callbacks
            .extend(watch_channel(&channel, self.port, &self.events));
        self.channel = Some(channel);
    }

    pub fn set_open(&mut self) {
        tracing::info!("Datagrams to {} now go over a direct link", self.address);
        self.open = true;
    }

    /// Sends a datagram over the link. Returns `false` if it is not open.
    pub fn send(&self, data: &[u8]) -> bool {
        match &self.channel {
            Some(channel) if self.open && channel.ready_state() == RtcDataChannelState::Open => {
                channel.send_with_u8_array(data).is_ok()
            }
            _ => false,
        }
    }
}
