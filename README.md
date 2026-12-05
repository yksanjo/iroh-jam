# iroh-jam

A shared drum machine that runs peer to peer in the browser. Open the page,
send the link, and everyone edits one 16-step pattern together. There's no
server: each tab runs a full [iroh](https://github.com/n0-computer/iroh) node
compiled to WebAssembly, and peers find each other with
[iroh-gossip](https://github.com/n0-computer/iroh-gossip).

```
┌───────────── browser tab ─────────────┐         ┌──── terminal ────┐
│ main.js  UI + Web Audio drum synth    │         │ jam-cli --bot    │
│   ▲ events (JSON)    │ toggle/hit/bpm │         │                  │
│ jam-wasm  (wasm-bindgen)              │         │ jam-core         │
│ jam-core  Pattern CRDT · signed msgs  │ gossip  │ (same code,      │
│ iroh + iroh-gossip  ──────────────────┼─relay──►│  native, QUIC)   │
└───────────────────────────────────────┘         └──────────────────┘
```

## Run it

Prerequisites: Rust, `wasm-pack` (`cargo install wasm-pack`), Python 3 (or
any static file server). On macOS you also need `brew install llvm`, because
iroh's TLS crypto (`ring`) compiles C to wasm and Apple's clang can't target
wasm. `build-wasm.sh` finds Homebrew's clang automatically.

```sh
./build-wasm.sh                                  # → web/pkg
python3 -m http.server 8080 --directory web      # serve the page
open http://localhost:8080                       # "Start a jam", copy the invite link
```

Open the invite link in a second browser or on another machine. To join from
a terminal, or to have a bot jam along:

```sh
cargo run -p jam-cli -- --bot --name robot create     # prints a browser URL
cargo run -p jam-cli -- join jam…                     # join a browser's jam
```

## How it works

- **Connectivity.** Browsers can't send raw UDP, so in Wasm iroh connects
  through n0's public relays over WebSocket. The native CLI uses QUIC directly,
  with hole punching. Both speak the same protocol.
- **Membership & broadcast.** One iroh-gossip topic per jam. The `jam…`
  ticket holds the topic id and a few bootstrap peer addresses, and fits in a
  URL fragment. Fragments are never sent to the web server.
- **State.** The pattern is a grid of last-writer-wins registers with Lamport
  stamps (a small state-based CRDT). Edits are broadcast as single-cell
  updates. When a new neighbour connects, both sides send their full replica
  (under 1 KB), so late joiners converge without any history replay.
- **Authenticity.** Gossip forwards messages through other peers, so every
  message is signed with the author's endpoint key. Stamps must name their
  signer, and forged or tampered messages are dropped.
- **Timing.** There are no clock-sync messages. Step *n* starts at
  `n × stepDuration` after the Unix epoch, so every peer with an NTP-synced
  clock plays the same step at nearly the same moment. Live pad hits (keys
  `1`–`6`) are sent right away and played on arrival.

## Tests

```sh
cargo test -p jam-core
```

There are unit tests for CRDT convergence (commutativity, idempotence, tie
breaks), message signing and forgery rejection, and ticket round-trips. The
integration test starts two real gossip peers on loopback, with no internet
needed. It checks late-joiner catch-up, edits in both directions, tempo,
names, live hits, and identical final replicas.

I also tested it end to end in Chrome against a native `jam-cli --bot` over
the public relays: catch-up, edits both ways, and names.

## Dependencies

| Crate | Why |
|-------|-----|
| `iroh` (tls-ring) | endpoint, relays, QUIC; builds for `wasm32-unknown-unknown` |
| `iroh-gossip` | topic membership + broadcast |
| `iroh-base`, `iroh-tickets` | keys/signatures, standard ticket encoding |
| `serde`, `postcard` | compact wire format (already used inside iroh) |
| `tokio` (sync only), `n0-future` | channels and runtime-agnostic task spawning |
| `wasm-bindgen`, `wasm-bindgen-futures`, `js-sys`, `serde_json`, `console_error_panic_hook` | browser bindings |
| `clap` (cli only) | CLI parsing |

## Limitations

- Relay-only in the browser, so latency is relay round-trip (usually tens of
  milliseconds). That's fine for pattern editing; live hits feel slightly
  late.
- Anyone with the link can edit (it's a jam). The CRDT trusts participants.
  A malicious peer could send huge Lamport counters.
- Wall-clock phase lock is only as good as each machine's NTP sync.
