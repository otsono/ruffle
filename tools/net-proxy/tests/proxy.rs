use futures::{SinkExt, StreamExt};
use ruffle_net_proxy::protocol::{
    ACCEPTED, BIND, CLOSED, DATA, DATAGRAM, LISTEN, PEER, RESOLVE, SIGNAL, put_address,
    take_address,
};
use ruffle_net_proxy::{Config, serve};
use std::net::SocketAddr;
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
        ..Default::default()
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
        ..Default::default()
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

    // The proxy says that the datagram comes from one of its own sockets,
    // and which of the two is to make the offer for a direct link.
    let peer = next_binary(&mut b).await;
    assert_eq!(peer[0], PEER);
    let (from, role) = take_address(&peer[1..]).unwrap();
    assert_eq!(from, a_address);
    assert_eq!(role, [u8::from(b_address.port() < a_address.port())]);

    let received = next_binary(&mut b).await;
    assert_eq!(received[0], DATAGRAM);
    let (from, payload) = take_address(&received[1..]).unwrap();
    assert_eq!(from, a_address);
    assert_eq!(payload, b"hello");

    // Signalling goes to the socket with the port it names, and arrives with
    // the port of the socket it came from.
    let mut signal = vec![SIGNAL];
    signal.extend_from_slice(&a_address.port().to_be_bytes());
    signal.extend_from_slice(b"an offer");
    send(&mut b, signal).await;
    let received = next_binary(&mut a).await;
    assert_eq!(received[0], SIGNAL);
    assert_eq!(received[1..3], b_address.port().to_be_bytes());
    assert_eq!(&received[3..], b"an offer");
}

#[tokio::test]
async fn host_names_are_resolved() {
    let proxy = start(Config {
        allow_udp: true,
        ..Default::default()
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
        ..Default::default()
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
        ..Default::default()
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
        ..Default::default()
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
