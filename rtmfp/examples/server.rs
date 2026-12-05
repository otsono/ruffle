//! `server [ADDRESS]` runs a minimal RTMFP server for local development, on
//! `0.0.0.0:1935` unless another address is given.
//!
//! It accepts every connection, tells one member of a group about each new
//! member, and redirects a peer lookup to the address it saw that peer at.
//! It is the server the tests in `tests/groups.rs` run against, and is not
//! meant to be put on the internet.

#[path = "../tests/common/server.rs"]
mod server;

use std::net::UdpSocket;
use std::time::{Duration, Instant};

fn main() {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "0.0.0.0:1935".to_string());
    let socket = UdpSocket::bind(&address).expect("the address to be free");
    socket
        .set_read_timeout(Some(Duration::from_millis(10)))
        .expect("a read timeout");
    let mut server = server::Server::new(socket.local_addr().expect("a local address"));
    println!("listening on rtmfp://{}", server.address);

    let start = Instant::now();
    let mut buffer = [0; 65536];
    loop {
        let now = start.elapsed().as_millis() as u64;
        if let Ok((len, from)) = socket.recv_from(&mut buffer)
            && server.handle_datagram(from, &buffer[..len], now).is_none()
        {
            println!("{from}: a datagram that was not understood");
        }
        server.handle_timeout(now);
        while let Some((to, datagram)) = server.out.pop_front() {
            let _ = socket.send_to(&datagram, to);
        }
    }
}
