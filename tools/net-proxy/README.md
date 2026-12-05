# ruffle_net_proxy

A WebSocket proxy that gives Ruffle on the web the sockets a browser does not
have: TCP, TLS, UDP, and listening TCP sockets.

A browser can only open WebSockets and WebRTC connections. Content that uses
`Socket`, `SecureSocket`, `DatagramSocket`, `ServerSocket`, or a
`NetConnection` to an `rtmfp://` address needs something outside the browser
to open the real socket. This is that something.

## Where to run it

- **On a server**, as a relay for the players of a site. Every datagram and
  connection goes through it, so it adds a network hop. Other players see the
  relay's address.
- **On the player's own machine**. The sockets are then that machine's own, as
  they would be in the desktop player: nothing is relayed, and other players
  see the player's own address. The page connects to `ws://127.0.0.1:8181`.

The program and the protocol are the same in both cases.

## Usage

```
ruffle_net_proxy --listen 127.0.0.1:8181 \
    --origin https://example.com \
    --allow-tcp lobby.example.com:443 \
    --udp
```

Nothing is allowed unless an option allows it:

| Option                   | Allows                                             |
|--------------------------|----------------------------------------------------|
| `--origin <ORIGIN>`      | Pages of this origin to use the proxy. `*` is any. |
| `--allow-tcp <HOST:PORT>`| TCP and TLS connections to this host. `*` is any.  |
| `--udp`                  | Datagram sockets, which can send to any address.   |
| `--listen-sockets`       | Listening TCP sockets.                             |

`--advertise <IP>` sets the address other machines reach the proxy's datagram
sockets at, when it is not the one the machine sees for itself (behind NAT).

A client that sends no `Origin` header is not a web page, and is always
allowed. Set `--origin` carefully when the proxy runs on a player's machine:
it is what stops any other site from using that machine's network.

## In the page

```js
player.ruffle().load({
    url: "movie.swf",
    // TCP and TLS: one entry for each host the movie connects to.
    socketProxy: [
        { host: "lobby.example.com", port: 443, proxyUrl: "ws://127.0.0.1:8181/tls/lobby.example.com/443" },
    ],
    // UDP: DatagramSocket, and NetConnection over RTMFP.
    datagramProxy: "ws://127.0.0.1:8181/udp",
    // ServerSocket.
    serverSocketProxy: "ws://127.0.0.1:8181/listen",
    // For direct links between two players of the same proxy. See below.
    datagramIceServers: ["stun:stun.example.com:3478"],
});
```

## Direct links between browsers

When two datagram sockets of the same proxy send to each other, the proxy
tells both clients. Ruffle then opens a WebRTC data channel between the two
browsers and sends those datagrams over it, with the proxy only carrying the
signalling. If the channel cannot be opened, the datagrams keep going through
the proxy.

This makes a relay on a server usable for peer-to-peer content: the server
introduces the players, and their traffic is direct. A player that is not a
browser, such as the desktop player or Flash Player itself, is still reached
through the proxy's UDP socket.

## Protocol

See [`src/protocol.rs`](src/protocol.rs).
