//! The messages two Ruffle players exchange to set up a direct link for an
//! RTMFP socket, when at least one of them runs in a browser.
//!
//! A browser can only reach other machines directly over WebRTC, so the
//! datagrams of its RTMFP sockets go through a proxy. When the far end of an
//! RTMFP conversation is another Ruffle player, the two can set up a WebRTC
//! data channel and send that conversation's datagrams over it instead.
//!
//! The messages travel as datagrams on the RTMFP socket itself, to the address
//! the conversation already uses. Each starts with [MAGIC], which a valid
//! RTMFP packet never does in practice, and Ruffle takes them out before RTMFP
//! sees them. A peer that isn't Ruffle (the AIR runtime, Flash Player, or an
//! RTMFP server) drops them, as it does any packet it cannot decrypt.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// How every message starts.
pub const MAGIC: &[u8; 12] = b"\0RuffleLink\0";

const HELLO: u8 = 1;
const SIGNAL: u8 = 2;

/// A message for setting up a direct link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkMessage {
    /// Sent to each new RTMFP peer: what this player is, and the address it
    /// sees the peer at. The player with the higher `nonce` makes the offer.
    Hello {
        browser: bool,
        nonce: u64,
        seen_as: SocketAddr,
    },
    /// WebRTC signalling: a session description or an ICE candidate, as the
    /// JSON a browser's `RTCSessionDescription` or `RTCIceCandidate` gives.
    Signal(String),
}

impl LinkMessage {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        match self {
            Self::Hello {
                browser,
                nonce,
                seen_as,
            } => {
                out.push(HELLO);
                out.push(u8::from(*browser));
                out.extend_from_slice(&nonce.to_be_bytes());
                match seen_as.ip() {
                    IpAddr::V4(ip) => {
                        out.push(4);
                        out.extend_from_slice(&ip.octets());
                    }
                    IpAddr::V6(ip) => {
                        out.push(16);
                        out.extend_from_slice(&ip.octets());
                    }
                }
                out.extend_from_slice(&seen_as.port().to_be_bytes());
            }
            Self::Signal(text) => {
                out.push(SIGNAL);
                out.extend_from_slice(text.as_bytes());
            }
        }
        out
    }

    /// Reads a message, or returns `None` if `data` isn't one.
    pub fn decode(data: &[u8]) -> Option<Self> {
        let rest = data.strip_prefix(MAGIC)?;
        let (&kind, rest) = rest.split_first()?;
        match kind {
            HELLO => {
                let (&browser, rest) = rest.split_first()?;
                let nonce = u64::from_be_bytes(rest.get(..8)?.try_into().ok()?);
                let (&len, rest) = rest[8..].split_first()?;
                let len = usize::from(len);
                let ip = match len {
                    4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(rest.get(..4)?).ok()?)),
                    16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(rest.get(..16)?).ok()?)),
                    _ => return None,
                };
                let port = u16::from_be_bytes(rest.get(len..len + 2)?.try_into().ok()?);
                Some(Self::Hello {
                    browser: browser == 1,
                    nonce,
                    seen_as: SocketAddr::new(ip, port),
                })
            }
            SIGNAL => Some(Self::Signal(String::from_utf8(rest.to_vec()).ok()?)),
            _ => None,
        }
    }
}

/// Whether two players should set up a direct link: only when at least one
/// of them is in a browser, since two others already reach each other.
pub fn wants_link(own_browser: bool, peer_browser: bool) -> bool {
    own_browser || peer_browser
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for message in [
            LinkMessage::Hello {
                browser: true,
                nonce: 0x0102_0304_0506_0708,
                seen_as: "203.0.113.7:27300".parse().unwrap(),
            },
            LinkMessage::Hello {
                browser: false,
                nonce: 1,
                seen_as: "[2001:db8::1]:1935".parse().unwrap(),
            },
            LinkMessage::Signal(r#"{"type":"offer","sdp":"v=0"}"#.to_string()),
        ] {
            assert_eq!(LinkMessage::decode(&message.encode()), Some(message));
        }
    }

    #[test]
    fn other_datagrams_are_not_messages() {
        assert_eq!(LinkMessage::decode(b""), None);
        assert_eq!(
            LinkMessage::decode(b"\x0d\x8f\x31\x02 an RTMFP packet"),
            None
        );
        let mut short = MAGIC.to_vec();
        short.extend_from_slice(&[HELLO, 1, 0, 0]);
        assert_eq!(LinkMessage::decode(&short), None);
    }
}
