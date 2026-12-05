//! Core of iroh-jam: a shared 16-step drum pattern synced over iroh-gossip.
//!
//! - [`state`]: the pattern as last-writer-wins registers (a tiny CRDT)
//! - [`proto`]: signed gossip messages
//! - [`ticket`]: `jam…` tickets (topic + bootstrap peers)
//! - [`session`] (feature `net`): the iroh endpoint + gossip session, which
//!   works natively and in the browser

pub mod proto;
pub mod state;
pub mod ticket;

#[cfg(feature = "net")]
pub mod session;

#[cfg(feature = "net")]
pub use session::{Jam, JamEvent};
pub use ticket::JamTicket;
