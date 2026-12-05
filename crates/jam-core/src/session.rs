//! The networked jam: one iroh-gossip topic per jam. Runs unchanged on
//! native (tokio) and in the browser (wasm, relay-only connections).

use std::sync::{Arc, Mutex};

use anyhow::Result;
use bytes::Bytes;
use iroh::{Endpoint, EndpointAddr, SecretKey, address_lookup::MemoryLookup, protocol::Router};
use iroh_gossip::{ALPN as GOSSIP_ALPN, Event, Gossip, GossipReceiver, GossipSender, TopicId};
use n0_future::StreamExt;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::{
    proto::{self, MAX_NAME_LEN, Msg},
    state::{Cell, Clock, Pattern, ROWS, STEPS, author_tag},
    ticket::JamTicket,
};

/// Events for the UI. Serialises to `{"type": "pattern", ...}` etc.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum JamEvent {
    Pattern { grid: Vec<Vec<bool>>, bpm: u16 },
    Hit { row: u8, peer: String },
    PeerUp { peer: String },
    PeerDown { peer: String },
    Name { peer: String, name: String },
}

struct State {
    pattern: Pattern,
    clock: Clock,
    seq: u64,
    name: String,
}

struct Shared {
    secret: SecretKey,
    sender: GossipSender,
    state: Mutex<State>,
    events: mpsc::UnboundedSender<JamEvent>,
}

impl Shared {
    /// Sign a message with the next sequence number (no await while locked).
    fn sign(&self, state: &mut State, msg: &Msg) -> Bytes {
        state.seq += 1;
        proto::encode(&self.secret, state.seq, msg).into()
    }

    fn emit(&self, ev: JamEvent) {
        let _ = self.events.send(ev);
    }

    fn emit_pattern(&self, p: &Pattern) {
        self.emit(JamEvent::Pattern {
            grid: p.grid(),
            bpm: p.bpm,
        });
    }
}

pub struct Jam {
    shared: Arc<Shared>,
    endpoint: Endpoint,
    router: Router,
    topic: [u8; 32],
    bootstrap: Vec<EndpointAddr>,
    recv_task: n0_future::task::JoinHandle<()>,
}

impl Jam {
    /// Start a new jam (`ticket = None`) or join one. Returns the jam and
    /// its event stream. The caller owns the endpoint configuration.
    pub async fn start(
        endpoint: Endpoint,
        ticket: Option<JamTicket>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<JamEvent>)> {
        let gossip = Gossip::builder().spawn(endpoint.clone());
        let router = Router::builder(endpoint.clone())
            .accept(GOSSIP_ALPN, gossip.clone())
            .spawn();

        let (topic, bootstrap) = match ticket {
            Some(t) => (t.topic, t.peers),
            // A fresh random topic. Reuses iroh's CSPRNG-backed key generator
            // rather than pulling in `rand`.
            None => (SecretKey::generate().to_bytes(), Vec::new()),
        };

        // Tell iroh how to reach the bootstrap peers (from the ticket).
        let lookup = MemoryLookup::new();
        for peer in &bootstrap {
            lookup.add_endpoint_info(peer.clone());
        }
        endpoint.address_lookup()?.add(lookup);

        let peer_ids = bootstrap.iter().map(|p| p.id).collect();
        let (sender, receiver) = gossip
            .subscribe(TopicId::from_bytes(topic), peer_ids)
            .await?
            .split();

        let secret = endpoint.secret_key().clone();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                pattern: Pattern::default(),
                clock: Clock::new(author_tag(&secret.public())),
                seq: 0,
                name: String::new(),
            }),
            secret,
            sender,
            events: events_tx,
        });
        shared.emit_pattern(&Pattern::default());

        let recv_task = n0_future::task::spawn(receive_loop(shared.clone(), receiver));
        let jam = Self {
            shared,
            endpoint,
            router,
            topic,
            bootstrap,
            recv_task,
        };
        Ok((jam, events_rx))
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// A ticket others can join with: us plus the peers we bootstrapped from.
    pub fn ticket(&self) -> JamTicket {
        let mut peers = vec![self.endpoint.addr()];
        peers.extend(self.bootstrap.iter().take(3).cloned());
        JamTicket {
            topic: self.topic,
            peers,
        }
    }

    pub fn pattern(&self) -> Pattern {
        self.shared.state.lock().unwrap().pattern.clone()
    }

    pub async fn toggle(&self, row: usize, step: usize) -> Result<()> {
        anyhow::ensure!(row < ROWS && step < STEPS, "cell out of range");
        let bytes = {
            let mut st = self.shared.state.lock().unwrap();
            let cell = Cell {
                on: !st.pattern.is_on(row, step),
                stamp: st.clock.tick(),
            };
            st.pattern.apply_cell(row, step, cell);
            self.shared.emit_pattern(&st.pattern);
            let msg = Msg::Cell {
                row: row as u8,
                step: step as u8,
                cell,
            };
            self.shared.sign(&mut st, &msg)
        };
        self.shared.sender.broadcast(bytes).await?;
        Ok(())
    }

    pub async fn set_bpm(&self, bpm: u16) -> Result<()> {
        let bytes = {
            let mut st = self.shared.state.lock().unwrap();
            let stamp = st.clock.tick();
            anyhow::ensure!(
                st.pattern.apply_bpm(bpm, stamp) || st.pattern.bpm == bpm,
                "bpm out of range"
            );
            self.shared.emit_pattern(&st.pattern);
            self.shared.sign(&mut st, &Msg::Bpm { bpm, stamp })
        };
        self.shared.sender.broadcast(bytes).await?;
        Ok(())
    }

    /// Live pad hit. The local UI plays it itself; peers get an event.
    pub async fn hit(&self, row: usize) -> Result<()> {
        anyhow::ensure!(row < ROWS, "row out of range");
        let bytes = {
            let mut st = self.shared.state.lock().unwrap();
            self.shared.sign(&mut st, &Msg::Hit { row: row as u8 })
        };
        self.shared.sender.broadcast(bytes).await?;
        Ok(())
    }

    pub async fn set_name(&self, name: &str) -> Result<()> {
        let name: String = name.chars().take(MAX_NAME_LEN).collect();
        let bytes = {
            let mut st = self.shared.state.lock().unwrap();
            st.name = name.clone();
            self.shared.sign(&mut st, &Msg::Hello { name })
        };
        self.shared.sender.broadcast(bytes).await?;
        Ok(())
    }

    pub async fn shutdown(self) -> Result<()> {
        self.recv_task.abort();
        self.router.shutdown().await?;
        Ok(())
    }
}

async fn receive_loop(shared: Arc<Shared>, mut receiver: GossipReceiver) {
    while let Some(event) = receiver.next().await {
        match event {
            Ok(Event::Received(m)) => handle_message(&shared, &m.content),
            Ok(Event::NeighborUp(id)) => {
                shared.emit(JamEvent::PeerUp {
                    peer: id.fmt_short().to_string(),
                });
                // Bring the new neighbour up to date (and introduce ourselves).
                let msgs = {
                    let mut st = shared.state.lock().unwrap();
                    let state = Msg::State(st.pattern.clone());
                    let mut out = vec![shared.sign(&mut st, &state)];
                    if !st.name.is_empty() {
                        let hello = Msg::Hello {
                            name: st.name.clone(),
                        };
                        out.push(shared.sign(&mut st, &hello));
                    }
                    out
                };
                for m in msgs {
                    let _ = shared.sender.broadcast_neighbors(m).await;
                }
            }
            Ok(Event::NeighborDown(id)) => shared.emit(JamEvent::PeerDown {
                peer: id.fmt_short().to_string(),
            }),
            Ok(_) => {} // Lagged, and future non-exhaustive variants
            Err(_) => break,
        }
    }
}

fn handle_message(shared: &Shared, bytes: &[u8]) {
    let Ok((from, msg)) = proto::decode(bytes) else {
        return; // unsigned, forged or garbage: drop silently
    };
    let peer = from.fmt_short().to_string();
    let mut st = shared.state.lock().unwrap();
    match msg {
        Msg::Cell { row, step, cell } => {
            st.clock.observe(cell.stamp.counter);
            if st.pattern.apply_cell(row as usize, step as usize, cell) {
                shared.emit_pattern(&st.pattern);
            }
        }
        Msg::Bpm { bpm, stamp } => {
            st.clock.observe(stamp.counter);
            if st.pattern.apply_bpm(bpm, stamp) {
                shared.emit_pattern(&st.pattern);
            }
        }
        Msg::State(p) => {
            st.clock.observe(p.max_counter());
            if st.pattern.merge(&p) {
                shared.emit_pattern(&st.pattern);
            }
        }
        Msg::Hit { row } if (row as usize) < ROWS => shared.emit(JamEvent::Hit { row, peer }),
        Msg::Hit { .. } => {}
        Msg::Hello { name } => {
            let name = name.chars().take(MAX_NAME_LEN).collect();
            shared.emit(JamEvent::Name { peer, name });
        }
    }
}
