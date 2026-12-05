# Online play: where this branch stands

This branch (`online-unified`) is a working branch, not something to send
upstream as it is. It holds everything needed to play an AIR game online in
Ruffle on desktop and on the web, in one place, so that work can carry on
from any machine. The `online-rig` folder is only for testing and is not part
of Ruffle.

## What is on the branch

Oldest first. The first group is open upstream as draft pull requests.

| Commits | What | Upstream |
|---|---|---|
| `avm2: Send unflushed Socket writes between frames` | Flash sends socket writes without `flush()` | ruffle-rs/ruffle#25482 |
| `avm2: Implement flash.net.GroupSpecifier` | | ruffle-rs/ruffle#25483 |
| SecureSocket, AIR descriptor, DatagramSocket, ServerSocket | AIR sockets on desktop | ruffle-rs/ruffle#25484 |
| `rtmfp:` crate, `avm2: Connect NetConnection over RTMFP...` | RTMFP and NetGroup | ruffle-rs/ruffle#25485 |
| `tools: Add a WebSocket proxy...` and the four `web:` commits | The network proxy, and sockets on the web through it | not sent |
| `avm2: Multiply two integers as integers...` | An integer multiply rule of Flash's JIT | not sent, description drafted |
| Math.pow, Event.RENDER, strokes, bitmap sampling, and the `core:` performance commits | Determinism and speed fixes from earlier work | separate pull requests, already open |
| `core: Add a portable_math feature...` | One math implementation for every build | not sent |

## Building

Desktop, on any platform:

```
cargo build --release -p ruffle_desktop
cargo build --release -p ruffle_net_proxy
cargo build --release -p ruffle_rtmfp --example server
```

Web (needs Node, and `wasm-bindgen-cli` of exactly the version in the root
`Cargo.toml`):

```
cd web
npm ci
npm run build --workspace=ruffle-core
npm run build --workspace=ruffle-selfhosted
```

The player is then in `web/packages/selfhosted/dist`.

This was only built on macOS, for Apple silicon, Intel and wasm. It was not
built on Windows or Linux.

## Testing

Unit and suite tests:

```
cargo test -p ruffle_rtmfp
cargo test -p ruffle_net_proxy
cargo test -p tests socket
cargo test -p tests multiply_integer_coerce
```

In a browser, with the pages in `online-rig/site`:

1. Copy `ruffle.js` and the `.wasm` file from `web/packages/selfhosted/dist`
   into `online-rig/site/ruffle/`, and each `online-rig/movies/<name>/test.swf`
   to `online-rig/site/<name>.swf`.
2. Run the proxy: `ruffle_net_proxy --udp --listen-sockets --allow-tcp 127.0.0.1:27341 --origin http://127.0.0.1:8765`
3. Run the dev RTMFP server: `target/release/examples/server 127.0.0.1:1935`
4. Serve the folder: `python3 -m http.server 8765 --bind 127.0.0.1 --directory online-rig/site`
5. Open `http://127.0.0.1:8765/index.html?movie=udp`, `?movie=tcp`, or
   `?movie=group&count=2`.

`online-rig/webrun.mjs` does step 5 in headless Chrome and prints what the
movies traced. The path to Chrome at its top is the macOS one.

`game.html` plays a game from `online-rig/site/game/`, which has to hold the
contents of the game's AIR package (the `.swf`, `META-INF`, and its data).
The proxy then also needs `--allow-tcp <the lobby host>:443`.

What passed, on macOS: the `udp`, `tcp` and `group` movies in headless
Chrome, the `group` movie between a browser and desktop Ruffle, and the
direct WebRTC link between two browser players of one proxy. The game boots
in the browser. A match was not played there.

## Open problems

**Math is not the same on every build.** Flash Player has no math routines
of its own: `Math.sin` and the rest call the operating system's math library.
Ruffle does the same through Rust, so a Ruffle build matches Flash only where
it ends up in the same library.

`online-rig/movies/mathdump` traces every result of 16 sweeps (4001 inputs
each) as raw bytes. `online-rig/mathref.py` compares such a dump with the
correctly rounded values and with another dump. Against AIR 29 on an Intel Mac
(`online-rig/reference/mathdump-air29-macos-x86.txt`):

| Build | Results that differ from AIR |
|---|---|
| Desktop, Intel Mac | none, in all 16 sweeps |
| Web | 2 of 4001 (atan2) up to 1675 of 4001 (tan); only `sqrt`, small `sin` and integer `pow` are the same |
| Desktop, Apple silicon | sin, cos, tan, asin, acos, exp and non-integer pow differ |

AIR's own results are not the correctly rounded ones (sin is off by one unit
in the last place for about one input in six, tan by up to three), so no
correctly rounded library reproduces them. They are whatever Apple's Intel
library computes.

**The `portable_math` switch.** `core/src/math.rs` is the one place `Math`
goes through. Built with `--features portable_math`, the desktop player uses
the pure-Rust `libm` crate instead of the system library; the web build always
does. With it on, Apple silicon, Intel Mac and web give identical results on
all 64,016 values of the dump
(`online-rig/reference/mathdump-ruffle-portable_math.txt`), so Ruffle players
agree with each other everywhere. They then differ from AIR on the Intel Mac
on 7,507 of them. With it off, a desktop build matches Flash on its own
system, as the Intel Mac build does, and nothing else. `online-rig/dumpdiff.py`
compares two dumps.

    cargo build --release -p ruffle_desktop --features portable_math

**What Flash Player does, from the open-source VM (avmplus).** The files are
`platform/win32/MathUtilsWin-inlines.h`, `platform/win32/MathUtilsWin.cpp`,
`platform/unix/MathUtilsUnix-inlines.h` and `core/MathUtils.cpp`:

| Function | Windows, 32-bit | Windows 64-bit, macOS, Linux |
|---|---|---|
| sin, cos, tan | C library | C library |
| atan, atan2 | x87 `fpatan` | C library |
| asin, acos | `atan2` with `sqrt(1 - x*x)` | C library |
| log | x87 `fyl2x` | C library |
| exp | x87 `f2xm1` and `fscale` | C library |
| pow, whole exponent | repeated multiplication | repeated multiplication |
| pow, other exponents | x87 `fyl2x`, `f2xm1`, `fscale` | C library |
| sqrt, floor, ceil | exact everywhere | exact everywhere |

So Flash Player itself does not give the same bits on every system: 32-bit
Windows uses the processor's own instructions for half of these, and
everything else uses that system's C library. Only the rows that are the same
in both columns are the same for every player. Content that stays in step
across systems cannot be depending on the rest bit for bit.

That leaves an open choice of what "the same as Flash" means, and it cannot
be settled from a Mac:

1. Run `online-rig/movies/mathdump/test.swf` in the real Flash Player or AIR
   on Windows and save what it traces.
2. `python3 online-rig/mathref.py <windows dump> online-rig/reference/mathdump-air29-macos-x86.txt`
   shows whether Flash on Windows and on the Mac agree with each other.
3. If they agree, there is one target, and Ruffle needs its own
   implementation of these functions that reproduces it on every build.
   If they do not, Flash players on different systems already compute
   different values, and the useful target is the Windows one, since that is
   where most players are. Ruffle on Windows then matches it for free, and
   the other builds need a port of that library's functions.

A game that keeps players in step by running the same simulation on each
machine falls out of step when these differ, if its simulation uses them.

**A desync in a real match.** One RTMFP match against a remote player on the
real client ran for about two and a half minutes on the Intel Mac build and
then fell out of step. That build lacked the determinism commits that are on
this branch now. Whether they, or the integer multiply fix, cure it has not
been checked with another match.

**Integer multiply, one case left.** A product kept in a Number local and
converted to an integer straight after is still multiplied as Numbers. See
the note in `core/src/avm2/optimizer/type_aware.rs`.

**Web sockets bind late.** On the web the proxy binds a socket a moment after
the movie asks, so `localPort` of a socket bound to port 0 reads 0 at first,
and a failed bind is not reported to the movie.

**Direct links need STUN across networks.** Without `datagramIceServers`, the
WebRTC link only forms between browsers on one network. It was only tested
on one machine.

**Not handled on the web:** a browser cannot be reached by the real Flash
Player directly. Those players are reached through the proxy's UDP socket,
which is direct only when the proxy runs on the player's own machine.
