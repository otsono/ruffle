//! Connections joining a group through a server, entirely in memory.
//!
//! The server is the minimal one in `common/server.rs`.

#[path = "common/server.rs"]
mod server;

use ruffle_rtmfp::amf0::Value;
use ruffle_rtmfp::{Config, Connection, Event, GroupId, Millis};
use server::{Server, random};
use std::net::SocketAddr;

const SPECIFIER: &str = "G:027f0201010103010c050e74657374011b00";

/// A server and some connections, with the datagrams between them.
struct Network {
    now: Millis,
    server: Server,
    clients: Vec<(SocketAddr, Connection)>,
    events: Vec<Vec<Event>>,
}

impl Network {
    fn new() -> Self {
        Self {
            now: 0,
            server: Server::new("10.0.0.1:1935".parse().unwrap()),
            clients: vec![],
            events: vec![],
        }
    }

    /// Adds a connection and returns its index.
    fn connect(&mut self) -> usize {
        let index = self.clients.len();
        let address: SocketAddr = format!("10.0.1.{}:50000", index + 1).parse().unwrap();
        let config = Config {
            url: "rtmfp://10.0.0.1/app".to_string(),
            app: "app".to_string(),
            swf_url: String::new(),
            page_url: String::new(),
            flash_version: "WIN 32,0,0,465".to_string(),
            local_addresses: vec![address],
            verbose: false,
            trace_bytes: 0,
        };
        let seed = index as u64 + 2;
        let connection = Connection::new(config, self.server.address, random(seed), self.now);
        self.clients.push((address, connection));
        self.events.push(vec![]);
        index
    }

    /// Delivers every queued datagram, then lets 10 ms pass.
    fn step(&mut self) {
        let mut datagrams: Vec<(SocketAddr, SocketAddr, Vec<u8>)> = vec![];
        while let Some((to, datagram)) = self.server.out.pop_front() {
            datagrams.push((self.server.address, to, datagram));
        }
        for (address, connection) in &mut self.clients {
            while let Some((to, datagram)) = connection.poll_transmit() {
                datagrams.push((*address, to, datagram));
            }
        }
        for (from, to, datagram) in datagrams {
            if to == self.server.address {
                self.server.handle_datagram(from, &datagram, self.now);
            } else if let Some((_, connection)) =
                self.clients.iter_mut().find(|(address, _)| *address == to)
            {
                connection.handle_datagram(from, &datagram, self.now);
            }
        }

        self.now += 10;
        self.server.handle_timeout(self.now);
        for (index, (_, connection)) in self.clients.iter_mut().enumerate() {
            connection.handle_timeout(self.now);
            while let Some(event) = connection.poll_event() {
                self.events[index].push(event);
            }
        }
    }

    /// Steps until `done` holds, for up to 5 seconds.
    fn run_until(&mut self, done: impl Fn(&Self) -> bool) {
        for _ in 0..500 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("the network did not get there: {:?}", self.events);
    }

    fn client(&mut self, index: usize) -> &mut Connection {
        &mut self.clients[index].1
    }

    fn peer_id(&self, index: usize) -> [u8; 32] {
        self.clients[index].1.peer_id()
    }

    fn join(&mut self, index: usize) -> GroupId {
        let now = self.now;
        self.client(index).join_group(SPECIFIER, now).unwrap()
    }

    /// Whether every connection has as many neighbors as there are others.
    fn all_neighbors(&self, group: GroupId) -> bool {
        self.clients
            .iter()
            .all(|(_, connection)| connection.neighbor_count(group) == self.clients.len() - 1)
    }
}

#[test]
fn a_connection_is_accepted() {
    let mut network = Network::new();
    let a = network.connect();
    network.run_until(|network| network.clients[a].1.is_connected());

    let Event::Connected { info } = &network.events[a][0] else {
        panic!("not connected: {:?}", network.events[a]);
    };
    let code = info.get("code").and_then(Value::as_str);
    assert_eq!(code, Some("NetConnection.Connect.Success"));
    assert!(network.clients[a].1.far_id().is_some());
}

#[test]
fn two_members_become_neighbors_and_exchange_messages() {
    let mut network = Network::new();
    let a = network.connect();
    let b = network.connect();
    network.run_until(|network| network.clients.iter().all(|(_, c)| c.is_connected()));

    let group = network.join(a);
    assert_eq!(network.join(b), group);
    network.run_until(|network| network.all_neighbors(group));

    let connected = |peer_id| Event::NeighborConnected { group, peer_id };
    assert!(network.events[a].contains(&connected(network.peer_id(b))));
    assert!(network.events[b].contains(&connected(network.peer_id(a))));

    let now = network.now;
    let hello = b"\x02\x00\x05hello";
    assert_eq!(
        network.client(a).send_to_all_neighbors(group, hello, now),
        1
    );
    let reply = b"\x02\x00\x05reply";
    assert_eq!(
        network.client(b).send_to_all_neighbors(group, reply, now),
        1
    );

    let message = |from, data: &[u8]| Event::GroupMessage {
        group,
        from,
        data: data.to_vec(),
    };
    let expected_at_b = message(network.peer_id(a), hello);
    let expected_at_a = message(network.peer_id(b), reply);
    network.run_until(|network| {
        network.events[b].contains(&expected_at_b) && network.events[a].contains(&expected_at_a)
    });
}

#[test]
fn members_the_server_did_not_introduce_meet_through_reports() {
    let mut network = Network::new();
    let a = network.connect();
    let b = network.connect();
    let c = network.connect();
    network.run_until(|network| network.clients.iter().all(|(_, c)| c.is_connected()));

    // The server only tells the newest member about each new one, so the
    // first and third have to learn of each other from the second's reports.
    let group = network.join(a);
    network.join(b);
    network.join(c);
    network.run_until(|network| network.all_neighbors(group));

    let now = network.now;
    let value = b"\x02\x00\x03all";
    assert_eq!(
        network.client(c).send_to_all_neighbors(group, value, now),
        2
    );
    let expected = Event::GroupMessage {
        group,
        from: network.peer_id(c),
        data: value.to_vec(),
    };
    network.run_until(|network| {
        network.events[a].contains(&expected) && network.events[b].contains(&expected)
    });
}

#[test]
fn a_member_that_leaves_is_no_longer_a_neighbor() {
    let mut network = Network::new();
    let a = network.connect();
    let b = network.connect();
    network.run_until(|network| network.clients.iter().all(|(_, c)| c.is_connected()));
    let group = network.join(a);
    network.join(b);
    network.run_until(|network| network.all_neighbors(group));

    let now = network.now;
    network.client(a).leave_group(group, now);
    let gone = Event::NeighborDisconnected {
        group,
        peer_id: network.peer_id(a),
    };
    network.run_until(|network| network.events[b].contains(&gone));
    assert_eq!(network.clients[b].1.neighbor_count(group), 0);
}

#[test]
fn members_of_different_groups_do_not_become_neighbors() {
    let mut network = Network::new();
    let a = network.connect();
    let b = network.connect();
    network.run_until(|network| network.clients.iter().all(|(_, c)| c.is_connected()));

    let group = network.join(a);
    let now = network.now;
    let other = network
        .client(b)
        .join_group("G:027f0201010103010c050e6f74686572011b00", now)
        .unwrap();
    assert_ne!(group, other);
    for _ in 0..200 {
        network.step();
    }
    assert_eq!(network.clients[a].1.neighbor_count(group), 0);
    assert_eq!(network.clients[b].1.neighbor_count(other), 0);
}
