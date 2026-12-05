use futures::{SinkExt, StreamExt};
use ruffle_net_proxy::protocol::{
    ACCEPTED, BIND, CLOSED, DATA, DATAGRAM, ERROR, LISTEN, RESOLVE, put_address, take_address,
};
use ruffle_net_proxy::{Config, is_public, serve};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn start(config: Config) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, Arc::new(config)));
    address
}

/// A proxy for tests, which all happen on this machine.
fn local() -> Config {
    Config {
        allow_private: true,
        bind_address: Some(IpAddr::from([127, 0, 0, 1])),
        ..Default::default()
    }
}

async fn next_binary(client: &mut Client) -> Vec<u8> {
    loop {
        if let Message::Binary(data) = client.next().await.unwrap().unwrap() {
            return data.to_vec();
        }
    }
}

async fn send(client: &mut Client, data: Vec<u8>) {
    client.send(Message::Binary(data.into())).await.unwrap();
}

/// Opens a datagram socket bound to any local port and returns its address.
async fn bind(client: &mut Client) -> SocketAddr {
    let mut bind = vec![BIND];
    put_address(&mut bind, "127.0.0.1:0".parse().unwrap());
    send(client, bind).await;
    let bound = next_binary(client).await;
    assert_eq!(bound[0], BIND);
    let (address, reachable) = take_address(&bound[1..]).unwrap();
    assert_eq!(take_address(reachable), Some((address, &[][..])));
    address
}

#[tokio::test]
async fn datagrams_go_both_ways() {
    let proxy = start(Config {
        allow_udp: true,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    let bound = bind(&mut client).await;

    let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let peer_address = peer.local_addr().unwrap();

    let mut datagram = vec![DATAGRAM];
    put_address(&mut datagram, peer_address);
    datagram.extend_from_slice(b"to the peer");
    send(&mut client, datagram).await;
    let mut buffer = [0; 64];
    let (len, from) = peer.recv_from(&mut buffer).await.unwrap();
    assert_eq!(&buffer[..len], b"to the peer");
    assert_eq!(from, bound);

    peer.send_to(b"to the client", bound).await.unwrap();
    let received = next_binary(&mut client).await;
    assert_eq!(received[0], DATAGRAM);
    let (from, payload) = take_address(&received[1..]).unwrap();
    assert_eq!(from, peer_address);
    assert_eq!(payload, b"to the client");
}

#[tokio::test]
async fn two_clients_reach_each_other() {
    let proxy = start(Config {
        allow_udp: true,
        ..local()
    })
    .await;
    let (mut a, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    let (mut b, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    let a_address = bind(&mut a).await;
    let b_address = bind(&mut b).await;

    let mut datagram = vec![DATAGRAM];
    put_address(&mut datagram, b_address);
    datagram.extend_from_slice(b"hello");
    send(&mut a, datagram).await;

    let received = next_binary(&mut b).await;
    assert_eq!(received[0], DATAGRAM);
    let (from, payload) = take_address(&received[1..]).unwrap();
    assert_eq!(from, a_address);
    assert_eq!(payload, b"hello");
}

/// Asks the proxy to resolve a name, which it answers after everything sent
/// before it.
async fn resolve(client: &mut Client, host: &str) -> Option<SocketAddr> {
    let mut resolve = vec![RESOLVE];
    resolve.extend_from_slice(&1935u16.to_be_bytes());
    resolve.extend_from_slice(host.as_bytes());
    send(client, resolve).await;
    let answer = next_binary(client).await;
    assert_eq!(answer[0], RESOLVE);
    take_address(&answer[1..]).map(|(address, _)| address)
}

#[tokio::test]
async fn private_addresses_are_not_reached() {
    let proxy = start(Config {
        allow_udp: true,
        allow_private: false,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    bind(&mut client).await;

    let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut datagram = vec![DATAGRAM];
    put_address(&mut datagram, peer.local_addr().unwrap());
    datagram.extend_from_slice(b"to a private address");
    send(&mut client, datagram).await;
    // Names that resolve to private addresses resolve to nothing.
    assert_eq!(resolve(&mut client, "localhost").await, None);
    let mut buffer = [0; 64];
    assert!(peer.try_recv_from(&mut buffer).is_err());

    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:10.0.0.1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["1.1.1.1", "198.255.90.146", "2606:4700::1111"] {
        assert!(is_public(ip.parse().unwrap()), "{ip}");
    }
}

#[tokio::test]
async fn datagrams_over_the_rate_are_dropped() {
    let proxy = start(Config {
        allow_udp: true,
        datagram_rate: 100,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    bind(&mut client).await;

    let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for _ in 0..2 {
        let mut datagram = vec![DATAGRAM];
        put_address(&mut datagram, peer.local_addr().unwrap());
        datagram.extend_from_slice(b"ten bytes!");
        send(&mut client, datagram).await;
    }
    resolve(&mut client, "localhost").await;
    let mut buffer = [0; 64];
    assert_eq!(peer.recv_from(&mut buffer).await.unwrap().0, 10);
    assert!(peer.try_recv_from(&mut buffer).is_err());
}

#[tokio::test]
async fn only_allowed_ports_are_bound() {
    let proxy = start(Config {
        allow_udp: true,
        ports: 40000..=40999,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    let address = bind(&mut client).await;
    assert!((40000..=40999).contains(&address.port()));

    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    let mut bind = vec![BIND];
    put_address(&mut bind, "127.0.0.1:12345".parse().unwrap());
    send(&mut client, bind).await;
    assert_eq!(next_binary(&mut client).await[0], ERROR);
}

#[tokio::test]
async fn sockets_per_client_are_limited() {
    let proxy = start(Config {
        allow_udp: true,
        max_per_client: 1,
        ..local()
    })
    .await;
    let (first, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    assert!(connect_async(format!("ws://{proxy}/udp")).await.is_err());
    drop(first);
    // The slot is given back once the first socket has closed.
    let mut tries = 0;
    while connect_async(format!("ws://{proxy}/udp")).await.is_err() {
        tries += 1;
        assert!(tries < 1000);
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn the_client_address_header_is_required_when_set() {
    let proxy = start(Config {
        allow_udp: true,
        client_address_header: Some("X-Forwarded-For".to_string()),
        max_per_client: 1,
        ..local()
    })
    .await;
    assert!(connect_async(format!("ws://{proxy}/udp")).await.is_err());

    let forwarded = |value: &str| {
        let mut request = format!("ws://{proxy}/udp").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("X-Forwarded-For", value.parse().unwrap());
        request
    };
    // Only the last address counts, as it is the one the reverse proxy added.
    let _a = connect_async(forwarded("1.2.3.4, 5.6.7.8")).await.unwrap();
    let _b = connect_async(forwarded("5.6.7.8, 9.9.9.9")).await.unwrap();
    assert!(connect_async(forwarded("1.1.1.1, 9.9.9.9")).await.is_err());
}

#[tokio::test]
async fn host_names_are_resolved() {
    let proxy = start(Config {
        allow_udp: true,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/udp")).await.unwrap();
    bind(&mut client).await;

    let mut resolve = vec![RESOLVE];
    resolve.extend_from_slice(&1935u16.to_be_bytes());
    resolve.extend_from_slice(b"localhost");
    send(&mut client, resolve).await;
    let answer = next_binary(&mut client).await;
    assert_eq!(answer[0], RESOLVE);
    let (address, _) = take_address(&answer[1..]).unwrap();
    assert_eq!(address, "127.0.0.1:1935".parse().unwrap());

    let mut resolve = vec![RESOLVE];
    resolve.extend_from_slice(&1935u16.to_be_bytes());
    resolve.extend_from_slice(b"no-such-host.invalid");
    send(&mut client, resolve).await;
    assert_eq!(next_binary(&mut client).await, [RESOLVE]);
}

#[tokio::test]
async fn tcp_is_forwarded() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = server.accept().await.unwrap();
        let mut buffer = [0; 64];
        let len = stream.read(&mut buffer).await.unwrap();
        stream.write_all(b"echo:").await.unwrap();
        stream.write_all(&buffer[..len]).await.unwrap();
    });

    let proxy = start(Config {
        allow_tcp: vec![format!("127.0.0.1:{port}")],
        ..local()
    })
    .await;
    let url = format!("ws://{proxy}/tcp/127.0.0.1/{port}");
    let (mut client, _) = connect_async(url).await.unwrap();
    send(&mut client, b"hello".to_vec()).await;

    let mut received = vec![];
    while received.len() < 10 {
        received.extend(next_binary(&mut client).await);
    }
    assert_eq!(received, b"echo:hello");
}

#[tokio::test]
async fn any_host_means_any_public_host() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let proxy = start(Config {
        allow_tcp: vec!["*".to_string()],
        allow_private: false,
        ..local()
    })
    .await;
    let url = format!("ws://{proxy}/tcp/127.0.0.1/{port}");
    let (mut client, _) = connect_async(url).await.unwrap();
    // The proxy closes the WebSocket without connecting.
    while let Some(Ok(message)) = client.next().await {
        assert!(matches!(message, Message::Close(_)));
    }
    drop(server);
}

#[tokio::test]
async fn what_is_not_allowed_is_refused() {
    let proxy = start(Config {
        allow_tcp: vec!["127.0.0.1:9".to_string()],
        allow_udp: false,
        origins: vec!["https://allowed.example".to_string()],
        ..Default::default()
    })
    .await;

    // A host that is not on the list, datagram and listening sockets, and an
    // unknown path.
    for path in [
        "tcp/127.0.0.1/10",
        "tls/example.com/443",
        "udp",
        "listen",
        "other",
    ] {
        assert!(connect_async(format!("ws://{proxy}/{path}")).await.is_err());
    }

    // A web page from another origin.
    let with_origin = |origin: &str| {
        let url = format!("ws://{proxy}/tcp/127.0.0.1/10");
        let mut request = url.into_client_request().unwrap();
        request
            .headers_mut()
            .insert("Origin", origin.parse().unwrap());
        request
    };
    assert!(
        connect_async(with_origin("https://other.example"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_allowed_origin_is_accepted() {
    let proxy = start(Config {
        allow_udp: true,
        origins: vec!["https://allowed.example".to_string()],
        ..local()
    })
    .await;
    let mut request = format!("ws://{proxy}/udp").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://allowed.example".parse().unwrap());
    let (mut client, _) = connect_async(request).await.unwrap();
    bind(&mut client).await;

    let mut request = format!("ws://{proxy}/udp").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://other.example".parse().unwrap());
    assert!(connect_async(request).await.is_err());
}

#[tokio::test]
async fn a_listening_socket_accepts_connections() {
    let proxy = start(Config {
        allow_listen: true,
        ..local()
    })
    .await;
    let (mut client, _) = connect_async(format!("ws://{proxy}/listen")).await.unwrap();
    let mut bind = vec![BIND];
    put_address(&mut bind, "127.0.0.1:0".parse().unwrap());
    send(&mut client, bind).await;
    let bound = next_binary(&mut client).await;
    assert_eq!(bound[0], BIND);
    let (address, _) = take_address(&bound[1..]).unwrap();
    send(&mut client, vec![LISTEN]).await;

    let mut stream = TcpStream::connect(address).await.unwrap();
    let accepted = next_binary(&mut client).await;
    assert_eq!(accepted[0], ACCEPTED);
    let id = accepted[1..5].to_vec();
    let (local, rest) = take_address(&accepted[5..]).unwrap();
    let (remote, _) = take_address(rest).unwrap();
    assert_eq!(local, address);
    assert_eq!(remote, stream.local_addr().unwrap());

    stream.write_all(b"from the connection").await.unwrap();
    let data = next_binary(&mut client).await;
    assert_eq!(data[0], DATA);
    assert_eq!(data[1..5], id);
    assert_eq!(&data[5..], b"from the connection");

    let mut reply = vec![DATA];
    reply.extend_from_slice(&id);
    reply.extend_from_slice(b"from the listener");
    send(&mut client, reply).await;
    let mut buffer = [0; 64];
    let len = stream.read(&mut buffer).await.unwrap();
    assert_eq!(&buffer[..len], b"from the listener");

    // Closing either end is reported to the other.
    drop(stream);
    let closed = next_binary(&mut client).await;
    assert_eq!(closed[0], CLOSED);
    assert_eq!(closed[1..5], id);

    let mut stream = TcpStream::connect(address).await.unwrap();
    let accepted = next_binary(&mut client).await;
    let mut close = vec![CLOSED];
    close.extend_from_slice(&accepted[1..5]);
    send(&mut client, close).await;
    assert_eq!(stream.read(&mut buffer).await.unwrap(), 0);
}
