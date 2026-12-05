//! A minimal RTMFP server for tests and local development.
//!
//! It accepts connections, tells one member of a group about each new
//! member, and redirects a peer lookup to the address of that peer.

use ruffle_rtmfp::amf0::{self, Value};
use ruffle_rtmfp::connection::CONNECTION_FLOW;
use ruffle_rtmfp::crypto::{self, DEFAULT_KEY, DhKey};
use ruffle_rtmfp::session::{FlowMessage, Session};
use ruffle_rtmfp::util::{Reader, put_chunk, put_u16, put_u32, put_vlu, put_vlu_bytes};
use ruffle_rtmfp::{Millis, Random};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;

pub const GROUP_FLOW: &[u8] = b"\x00GC";

/// A deterministic source of bytes, different for each seed.
pub fn random(seed: u64) -> Random {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    Box::new(move |bytes: &mut [u8]| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = (state >> 24) as u8;
        }
    })
}

struct Member {
    session: u32,
    group: Vec<u8>,
    /// The flow the member joined the group on.
    flow: u64,
}

pub struct Server {
    pub address: SocketAddr,
    random: Random,
    sessions: HashMap<u32, Session>,
    /// The address of each connected peer.
    peers: HashMap<[u8; 32], SocketAddr>,
    members: Vec<Member>,
    pub out: VecDeque<(SocketAddr, Vec<u8>)>,
}

impl Server {
    pub fn new(address: SocketAddr) -> Self {
        Self {
            address,
            random: random(1),
            sessions: HashMap::new(),
            peers: HashMap::new(),
            members: vec![],
            out: VecDeque::new(),
        }
    }

    fn random_bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut bytes = [0; N];
        (self.random)(&mut bytes);
        bytes
    }

    fn send_startup(&mut self, to: SocketAddr, session_id: u32, kind: u8, payload: &[u8]) {
        let mut packet = vec![0x0b];
        put_u16(&mut packet, 0);
        put_chunk(&mut packet, kind, payload);
        self.out
            .push_back((to, crypto::seal(&DEFAULT_KEY, session_id, &packet)));
    }

    /// Handles a datagram. Returns `None` if it made no sense.
    pub fn handle_datagram(
        &mut self,
        from: SocketAddr,
        datagram: &[u8],
        now: Millis,
    ) -> Option<()> {
        let session_id = crypto::session_id(datagram)?;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            let packet = session.open(datagram)?;
            let received = session.receive(&packet, from, now)?;
            for message in received.messages {
                self.message(session_id, message);
            }
            // A member that closes the flow it joined on has left the group.
            self.members.retain(|member| {
                member.session != session_id || !received.finished_flows.contains(&member.flow)
            });
            if received.closed {
                self.forget(session_id);
            }
            return Some(());
        }

        let packet = crypto::open(&DEFAULT_KEY, datagram)?;
        let mut reader = Reader::new(&packet);
        reader.bytes(3)?;
        let kind = reader.u8()?;
        let len = reader.u16()?;
        let mut payload = Reader::new(reader.bytes(usize::from(len))?);
        match kind {
            0x30 => {
                let mut discriminator = Reader::new(payload.vlu_bytes()?);
                let tag = payload.bytes(16)?;
                let mut option = Reader::new(discriminator.vlu_bytes()?);
                if option.vlu() == Some(0x0f) {
                    // A lookup of a peer: redirect it to the peer's address.
                    let peer_id: [u8; 32] = option.rest().try_into().ok()?;
                    if let Some(SocketAddr::V4(address)) = self.peers.get(&peer_id).copied() {
                        let mut redirect = vec![];
                        put_vlu_bytes(&mut redirect, tag);
                        redirect.push(0x02);
                        redirect.extend_from_slice(&address.ip().octets());
                        put_u16(&mut redirect, address.port());
                        self.send_startup(from, 0, 0x71, &redirect);
                    }
                } else {
                    // A hello for the server: answer with a cookie and a
                    // certificate that holds no key.
                    let cookie = self.random_bytes::<64>();
                    let mut answer = vec![];
                    put_vlu_bytes(&mut answer, tag);
                    put_vlu_bytes(&mut answer, &cookie);
                    answer.extend_from_slice(&[0x01, 0x0a]);
                    self.send_startup(from, 0, 0x70, &answer);
                }
            }
            0x38 => {
                let far_id = payload.u32()?;
                let _cookie = payload.vlu_bytes()?;
                let far_certificate = payload.vlu_bytes()?;
                let far_component = payload.vlu_bytes()?;
                // The certificate is one option: a group number and a key.
                let far_key = far_certificate.get(far_certificate.len().checked_sub(128)?..)?;
                let peer_id = crypto::sha256(far_certificate);

                // The server's key only lasts for this session, so it is
                // sent in the keying component.
                let key = DhKey::new(&self.random_bytes::<128>());
                let mut component = vec![];
                put_vlu(&mut component, key.public.len() as u64 + 2);
                component.extend_from_slice(&[0x0d, 0x02]);
                component.extend_from_slice(&key.public);
                component.extend_from_slice(&[0x41, 0x0e]);
                component.extend_from_slice(&self.random_bytes::<64>());

                let secret = key.shared_secret(far_key)?;
                let (encrypt, decrypt) = crypto::session_keys(&secret, &component, far_component);
                let nonces = (
                    crypto::hmac_sha256(&secret, &component),
                    crypto::hmac_sha256(&secret, far_component),
                );
                let near_id = u32::from_be_bytes(self.random_bytes()) | 1;
                let session = Session::new(
                    near_id,
                    far_id,
                    from,
                    encrypt,
                    decrypt,
                    true,
                    Some(peer_id),
                    nonces,
                    now,
                );
                self.sessions.insert(near_id, session);
                self.peers.insert(peer_id, from);

                let mut answer = vec![];
                put_u32(&mut answer, near_id);
                put_vlu_bytes(&mut answer, &component);
                answer.push(b'X');
                self.send_startup(from, far_id, 0x78, &answer);
            }
            _ => return None,
        }
        Some(())
    }

    fn message(&mut self, session_id: u32, message: FlowMessage) -> Option<()> {
        if message.signature == CONNECTION_FLOW {
            let values = amf0::read_all(message.data.get(5..)?);
            if values.first()?.as_str() == Some("connect") {
                let info = Value::Object(vec![(
                    "code".to_string(),
                    Value::String("NetConnection.Connect.Success".to_string()),
                )]);
                let mut result = vec![0x14, 0, 0, 0, 0];
                amf0::write(&mut result, &Value::String("_result".to_string()));
                amf0::write(&mut result, &Value::Number(1.0));
                amf0::write(&mut result, &Value::Null);
                amf0::write(&mut result, &info);
                let session = self.sessions.get_mut(&session_id)?;
                let flow = session.open_flow(CONNECTION_FLOW, Some(message.flow));
                session.send(flow, &result);
            }
        } else if message.signature == GROUP_FLOW {
            if message.data.get(..3)? != [0x01, 0x21, 0x15] {
                return None;
            }
            let group = message.data[3..].to_vec();
            let peer_id = self.sessions[&session_id].peer_id?;

            // Only the newest member is told about the new one. The others
            // find it through the reports of their neighbors.
            let newest = self
                .members
                .iter()
                .rev()
                .find(|member| member.group == group);
            if let Some(member) = newest {
                let mut notice = vec![0x0b];
                notice.extend_from_slice(&peer_id);
                let session = self.sessions.get_mut(&member.session)?;
                let flow = session.open_flow(GROUP_FLOW, Some(member.flow));
                session.send(flow, &notice);
            }
            self.members.push(Member {
                session: session_id,
                group,
                flow: message.flow,
            });
        }
        Some(())
    }

    fn forget(&mut self, session_id: u32) {
        if let Some(session) = self.sessions.remove(&session_id)
            && let Some(peer_id) = session.peer_id
        {
            self.peers.remove(&peer_id);
        }
        self.members.retain(|member| member.session != session_id);
    }

    pub fn handle_timeout(&mut self, now: Millis) {
        let mut dead = vec![];
        for (&id, session) in &mut self.sessions {
            session.transmit(now, &mut self.out);
            if session.is_dead(now) {
                dead.push(id);
            }
        }
        for id in dead {
            self.forget(id);
        }
    }
}
