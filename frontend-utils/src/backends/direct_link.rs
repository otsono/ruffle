//! Direct links from an RTMFP socket to Ruffle players in a browser, over
//! WebRTC data channels. See [ruffle_core::backend::direct_link].
//!
//! A browser's RTMFP datagrams reach this player through the browser's proxy.
//! Once a link is open, the conversation with that browser goes over the data
//! channel instead. The link runs on the RTMFP socket itself: its ICE, DTLS and
//! SCTP packets are told apart from RTMFP by the session they belong to, and
//! the address the browser already sends RTMFP to is this player's address
//! for ICE too.

use ruffle_core::backend::direct_link::{LinkMessage, wants_link};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::crypto::CryptoProvider;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// How many peers a socket says hello to, and how many links it keeps.
const MAX_PEERS: usize = 64;

/// What the socket should do after the links handled something.
pub enum LinkAction {
    /// Send a datagram on the socket.
    Send(SocketAddr, Vec<u8>),
    /// Hand a datagram to RTMFP, as received from an address.
    Deliver(SocketAddr, Vec<u8>),
}

struct Link {
    rtc: Rtc,
    channel: Option<ChannelId>,
    /// The offer this end made, until the answer arrives.
    pending: Option<SdpPendingOffer>,
}

/// The direct links of one RTMFP socket.
pub struct DirectLinks {
    nonce: u64,
    /// The RTMFP server, which is never sent a hello.
    server: SocketAddr,
    /// The address this socket has on this machine's network.
    local: SocketAddr,
    crypto: Arc<CryptoProvider>,
    /// The peers that were sent a hello.
    greeted: HashSet<SocketAddr>,
    /// The links to browser peers, by the address RTMFP knows them at.
    links: HashMap<SocketAddr, Link>,
    actions: Vec<LinkAction>,
    /// When the links next need [DirectLinks::timeout].
    wake: Option<Instant>,
}

impl DirectLinks {
    pub fn new(server: SocketAddr, local: SocketAddr) -> Self {
        Self {
            nonce: random_nonce(),
            server,
            local,
            crypto: Arc::new(crypto_provider()),
            greeted: HashSet::new(),
            links: HashMap::new(),
            actions: vec![],
            wake: None,
        }
    }

    /// When the links next need [DirectLinks::timeout].
    pub fn wake(&self) -> Option<Instant> {
        self.wake
    }

    /// Takes what the socket should do now.
    pub fn take_actions(&mut self) -> Vec<LinkAction> {
        std::mem::take(&mut self.actions)
    }

    fn greet(&mut self, peer: SocketAddr) {
        if peer == self.server || self.greeted.len() >= MAX_PEERS || !self.greeted.insert(peer) {
            return;
        }
        let hello = LinkMessage::Hello {
            browser: false,
            nonce: self.nonce,
            seen_as: peer,
        };
        self.actions.push(LinkAction::Send(peer, hello.encode()));
    }

    fn signal(&mut self, peer: SocketAddr, kind: &str, sdp: String) {
        let text = serde_json::json!({ "type": kind, "sdp": sdp }).to_string();
        self.actions
            .push(LinkAction::Send(peer, LinkMessage::Signal(text).encode()));
    }

    /// A datagram RTMFP sends to `to`.
    pub fn send(&mut self, to: SocketAddr, data: Vec<u8>) {
        self.greet(to);
        if let Some(link) = self.links.get_mut(&to)
            && let Some(mut channel) = link.channel.and_then(|id| link.rtc.channel(id))
            && channel.write(true, &data).is_ok()
        {
            self.poll();
            return;
        }
        self.actions.push(LinkAction::Send(to, data));
    }

    /// A datagram received on the socket from `from`.
    pub fn receive(&mut self, now: Instant, from: SocketAddr, data: Vec<u8>) {
        match LinkMessage::decode(&data) {
            Some(LinkMessage::Hello {
                browser,
                nonce,
                seen_as,
            }) => {
                self.greet(from);
                if wants_link(false, browser)
                    && !self.links.contains_key(&from)
                    && self.links.len() < MAX_PEERS
                    && let Some(link) = self.start(now, from, nonce, seen_as)
                {
                    self.links.insert(from, link);
                }
            }
            Some(LinkMessage::Signal(text)) => self.handle_signal(from, &text),
            None => {
                let input = Receive::new(Protocol::Udp, from, self.local, &data)
                    .ok()
                    .map(|receive| Input::Receive(now, receive));
                let link = input
                    .as_ref()
                    .and_then(|input| self.links.values_mut().find(|link| link.rtc.accepts(input)));
                match (link, input) {
                    (Some(link), Some(input)) => {
                        let _ = link.rtc.handle_input(input);
                    }
                    _ => self.actions.push(LinkAction::Deliver(from, data)),
                }
            }
        }
        self.poll();
    }

    /// Starts a link to a browser peer. The end with the higher nonce offers.
    fn start(
        &mut self,
        now: Instant,
        peer: SocketAddr,
        nonce: u64,
        seen_as: SocketAddr,
    ) -> Option<Link> {
        let mut rtc = Rtc::builder()
            .set_crypto_provider(self.crypto.clone())
            .build(now);
        if let Ok(host) = Candidate::host(self.local, "udp") {
            rtc.add_local_candidate(host);
        }
        // The browser sees this socket at `seen_as`, through the network
        // address translation in between, if any.
        if seen_as != self.local
            && let Ok(reflexive) = Candidate::server_reflexive(seen_as, self.local, "udp")
        {
            rtc.add_local_candidate(reflexive);
        }
        let mut link = Link {
            rtc,
            channel: None,
            pending: None,
        };
        if self.nonce > nonce {
            let mut api = link.rtc.sdp_api();
            // NOTE: Datagrams are neither ordered nor sent again, so the channel is not either.
            api.add_channel_with_config(ChannelConfig {
                label: "datagrams".to_string(),
                ordered: false,
                reliability: Reliability::MaxRetransmits { retransmits: 0 },
                ..Default::default()
            });
            let (offer, pending) = api.apply()?;
            link.pending = Some(pending);
            self.signal(peer, "offer", offer.to_sdp_string());
        }
        Some(link)
    }

    fn handle_signal(&mut self, peer: SocketAddr, text: &str) {
        let Some(link) = self.links.get_mut(&peer) else {
            return;
        };
        let Ok(signal) = serde_json::from_str::<serde_json::Value>(text) else {
            return;
        };
        let field = |name: &str| signal.get(name).and_then(|value| value.as_str());
        let answer = match (field("type"), field("sdp"), field("candidate")) {
            (Some("offer"), Some(sdp), _) => SdpOffer::from_sdp_string(sdp)
                .ok()
                .and_then(|offer| link.rtc.sdp_api().accept_offer(offer).ok()),
            (Some("answer"), Some(sdp), _) => {
                if let (Some(pending), Ok(answer)) =
                    (link.pending.take(), SdpAnswer::from_sdp_string(sdp))
                {
                    let _ = link.rtc.sdp_api().accept_answer(pending, answer);
                }
                None
            }
            // A browser hides its own addresses behind mDNS names, which
            // don't parse as candidates; its other candidates still work.
            (_, _, Some(candidate)) if !candidate.is_empty() => {
                if let Ok(candidate) = Candidate::from_sdp_string(candidate) {
                    link.rtc.add_remote_candidate(candidate);
                }
                None
            }
            _ => None,
        };
        if let Some(answer) = answer {
            self.signal(peer, "answer", answer.to_sdp_string());
        }
    }

    /// Runs the links' timers.
    pub fn timeout(&mut self, now: Instant) {
        for link in self.links.values_mut() {
            let _ = link.rtc.handle_input(Input::Timeout(now));
        }
        self.poll();
    }

    /// Collects what the links want to send and what they received, drops
    /// the links that closed, and notes when the links next need to run.
    fn poll(&mut self) {
        let mut next: Option<Instant> = None;
        let mut closed = vec![];
        for (&peer, link) in &mut self.links {
            loop {
                match link.rtc.poll_output() {
                    Ok(Output::Timeout(at)) => {
                        next = Some(next.map_or(at, |next| next.min(at)));
                        break;
                    }
                    Ok(Output::Transmit(transmit)) => self.actions.push(LinkAction::Send(
                        transmit.destination,
                        transmit.contents.to_vec(),
                    )),
                    Ok(Output::Event(Event::ChannelOpen(id, _))) => {
                        tracing::info!("Datagrams to {peer} now go over a direct link");
                        link.channel = Some(id);
                    }
                    Ok(Output::Event(Event::ChannelData(data))) => {
                        self.actions.push(LinkAction::Deliver(peer, data.data));
                    }
                    Ok(Output::Event(
                        Event::ChannelClose(_)
                        | Event::IceConnectionStateChange(IceConnectionState::Disconnected),
                    )) => {
                        closed.push(peer);
                        break;
                    }
                    Ok(Output::Event(_)) => {}
                    Err(error) => {
                        tracing::debug!("Direct link to {peer} failed: {error}");
                        closed.push(peer);
                        break;
                    }
                }
            }
            if !link.rtc.is_alive() {
                closed.push(peer);
            }
        }
        for peer in closed {
            // Datagrams to this peer go through its proxy again.
            self.links.remove(&peer);
        }
        self.wake = next;
    }
}

/// The crypto for DTLS: RustCrypto.
fn crypto_provider() -> CryptoProvider {
    str0m::crypto::from_feature_flags()
}

/// A number that two players are unlikely to both pick.
fn random_nonce() -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(Instant::now())
}

#[cfg(test)]
#[expect(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::Duration;
    use str0m::channel::ChannelData;

    const SERVER: &str = "198.51.100.1:1935";
    const DESKTOP: &str = "192.0.2.10:40000";
    const BROWSER: &str = "192.0.2.20:50000";

    /// The other end, a browser: a WebRTC session that answers the offer.
    struct Browser {
        rtc: Rtc,
        channel: Option<ChannelId>,
        got: Vec<Vec<u8>>,
    }

    impl Browser {
        fn new(now: Instant) -> Self {
            let mut rtc = Rtc::builder()
                .set_crypto_provider(Arc::new(crypto_provider()))
                .build(now);
            rtc.add_local_candidate(Candidate::host(BROWSER.parse().unwrap(), "udp").unwrap());
            Self {
                rtc,
                channel: None,
                got: vec![],
            }
        }

        /// Runs the session, returning the datagrams it sends.
        fn poll(&mut self) -> Vec<Vec<u8>> {
            let mut sent = vec![];
            while let Ok(output) = self.rtc.poll_output() {
                match output {
                    Output::Timeout(_) => break,
                    Output::Transmit(transmit) => sent.push(transmit.contents.to_vec()),
                    Output::Event(Event::ChannelOpen(id, _)) => self.channel = Some(id),
                    Output::Event(Event::ChannelData(ChannelData { data, .. })) => {
                        self.got.push(data)
                    }
                    Output::Event(_) => {}
                }
            }
            sent
        }
    }

    #[test]
    fn a_link_to_a_browser_carries_datagrams_both_ways() {
        let server: SocketAddr = SERVER.parse().unwrap();
        let desktop_address: SocketAddr = DESKTOP.parse().unwrap();
        let browser_address: SocketAddr = BROWSER.parse().unwrap();
        let mut now = Instant::now();
        let mut desktop = DirectLinks::new(server, desktop_address);
        // The desktop end makes the offer.
        desktop.nonce = u64::MAX;
        let mut browser = Browser::new(now);

        // Datagrams to the server go as they are, with no hello.
        desktop.send(server, b"to the server".to_vec());
        let actions = desktop.take_actions();
        assert_eq!(actions.len(), 1);
        assert!(
            matches!(&actions[0], LinkAction::Send(to, data) if *to == server && data == b"to the server")
        );

        // The browser says hello; the desktop says hello back and makes an offer.
        let hello = LinkMessage::Hello {
            browser: true,
            nonce: 0,
            seen_as: desktop_address,
        };
        desktop.receive(now, browser_address, hello.encode());
        let sent: Vec<Vec<u8>> = desktop
            .take_actions()
            .into_iter()
            .map(|action| match action {
                LinkAction::Send(to, data) => {
                    assert_eq!(to, browser_address);
                    data
                }
                LinkAction::Deliver(..) => panic!("a hello is not for RTMFP"),
            })
            .collect();
        assert!(matches!(
            LinkMessage::decode(&sent[0]),
            Some(LinkMessage::Hello { browser: false, .. })
        ));
        let Some(LinkMessage::Signal(offer)) = LinkMessage::decode(&sent[1]) else {
            panic!("expected an offer");
        };
        let offer: serde_json::Value = serde_json::from_str(&offer).unwrap();
        assert_eq!(offer["type"], "offer");
        let offer = SdpOffer::from_sdp_string(offer["sdp"].as_str().unwrap()).unwrap();
        let answer = browser.rtc.sdp_api().accept_offer(offer).unwrap();
        let answer = serde_json::json!({ "type": "answer", "sdp": answer.to_sdp_string() });
        desktop.receive(
            now,
            browser_address,
            LinkMessage::Signal(answer.to_string()).encode(),
        );

        // Both ends run, passing each other's packets, until a datagram went
        // each way over the channel.
        let mut sent_both = false;
        let mut desktop_got = false;
        for _ in 0..1000 {
            for data in browser.poll() {
                desktop.receive(now, browser_address, data);
            }
            for action in desktop.take_actions() {
                match action {
                    LinkAction::Send(to, data) => {
                        assert_ne!(data, b"from the desktop", "sent outside the channel");
                        assert_eq!(to, browser_address);
                        let receive =
                            Receive::new(Protocol::Udp, desktop_address, browser_address, &data)
                                .unwrap();
                        browser
                            .rtc
                            .handle_input(Input::Receive(now, receive))
                            .unwrap();
                    }
                    LinkAction::Deliver(from, data) => {
                        assert_eq!(from, browser_address);
                        assert_eq!(data, b"from the browser");
                        desktop_got = true;
                    }
                }
            }
            let desktop_open = desktop
                .links
                .get(&browser_address)
                .is_some_and(|link| link.channel.is_some());
            if !sent_both
                && desktop_open
                && let Some(id) = browser.channel
                && let Some(mut channel) = browser.rtc.channel(id)
            {
                channel.write(true, b"from the browser").unwrap();
                desktop.send(browser_address, b"from the desktop".to_vec());
                sent_both = true;
            }
            if desktop_got && browser.got.iter().any(|data| data == b"from the desktop") {
                return;
            }
            now += Duration::from_millis(10);
            desktop.timeout(now);
            browser.rtc.handle_input(Input::Timeout(now)).unwrap();
        }
        panic!("the link did not carry a datagram each way");
    }

    #[test]
    fn players_that_are_not_in_a_browser_get_no_link() {
        let mut desktop = DirectLinks::new(SERVER.parse().unwrap(), DESKTOP.parse().unwrap());
        let other: SocketAddr = BROWSER.parse().unwrap();
        let hello = LinkMessage::Hello {
            browser: false,
            nonce: 0,
            seen_as: DESKTOP.parse().unwrap(),
        };
        desktop.receive(Instant::now(), other, hello.encode());
        assert!(desktop.links.is_empty());
        // Only a hello back.
        let actions = desktop.take_actions();
        assert_eq!(actions.len(), 1);
        // And an RTMFP datagram from it goes to RTMFP.
        desktop.receive(Instant::now(), other, b"an RTMFP packet".to_vec());
        assert!(matches!(
            &desktop.take_actions()[..],
            [LinkAction::Deliver(from, data)] if *from == other && data == b"an RTMFP packet"
        ));
    }
}
