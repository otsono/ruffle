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

| Option                    | Allows                                                     |
|---------------------------|------------------------------------------------------------|
| `--origin <ORIGIN>`       | Pages of this origin to use the proxy. `*` is any.         |
| `--allow-tcp <HOST:PORT>` | TCP and TLS connections to this host. `*` is any public one. |
| `--udp`                   | Datagram sockets, which can send to any public address.    |
| `--listen-sockets`        | Listening TCP sockets.                                     |
| `--allow-private`         | Datagrams, and `*` connections, to loopback and private networks. |

A client that sends no `Origin` header is not a web page, and is always
allowed. Set `--origin` carefully when the proxy runs on a player's machine:
it is what stops any other site from using that machine's network.

`--allow-private` is for a proxy on a player's machine that should reach the
local network, like a desktop player would. Never use it on a server: it lets
anyone reach the server's own network.

### Limits

| Option                           | Default      | Limits                                              |
|----------------------------------|--------------|-----------------------------------------------------|
| `--max-per-client <N>`           | 16           | WebSockets one client address may have open.        |
| `--max-connections <N>`          | 1024         | WebSockets open in total.                           |
| `--datagram-rate <BYTES>`        | 262144       | Bytes per second each datagram socket may send.     |
| `--ports <FIRST-LAST>`           | 1024-65535   | Local ports datagram and listening sockets may use. |
| `--bind <IP>`                    | any          | Local address those sockets are bound to.           |

`--advertise <IP>` sets the address other machines reach the proxy's datagram
sockets at, when it is not the one the machine sees for itself (behind NAT).

Behind a reverse proxy such as nginx or Cloudflare, every client has the
reverse proxy's address. `--client-address-header X-Forwarded-For` (or
`CF-Connecting-IP`) takes the client's address from that header instead, so
the per-client limit works. Only use it when clients cannot reach this proxy
directly, since they could then write the header themselves.

TLS connections check the host's certificate with the system's verifier.

## In the page

Each host the movie connects to gets a `socketProxy` entry:

```js
player.ruffle().load({
    url: "movie.swf",
    socketProxy: [
        { host: "lobby.example.com", port: 443, proxyUrl: "wss://proxy.example.com/tls/lobby.example.com/443" },
    ],
});
```

Use the `tls` route for a host the movie reaches with `SecureSocket`, and the
`tcp` route for a plain `Socket`.

## Protocol

See [`src/protocol.rs`](src/protocol.rs).
