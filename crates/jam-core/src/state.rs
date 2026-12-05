//! The shared step-sequencer pattern: a grid of last-writer-wins registers.
//!
//! Every cell and the tempo carry a Lamport [`Stamp`]. Merging keeps the
//! higher stamp, so replicas converge no matter the order in which edits
//! arrive or how often they are repeated (a state-based CRDT).

use serde::{Deserialize, Serialize};

pub const ROWS: usize = 6;
pub const STEPS: usize = 16;
pub const ROW_NAMES: [&str; ROWS] = ["kick", "snare", "hat", "open hat", "clap", "bass"];
pub const MIN_BPM: u16 = 60;
pub const MAX_BPM: u16 = 200;
pub const DEFAULT_BPM: u16 = 112;

/// Lamport timestamp. Ordered by counter, then author, so ties between
/// concurrent edits resolve the same way everywhere.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Stamp {
    pub counter: u64,
    /// First 8 bytes of the author's endpoint id ([`author_tag`]).
    pub author: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub on: bool,
    pub stamp: Stamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern {
    /// Row-major, `ROWS * STEPS` cells. (A `Vec` because serde doesn't derive
    /// for large arrays; [`Pattern::is_valid`] checks the length.)
    cells: Vec<Cell>,
    pub bpm: u16,
    pub bpm_stamp: Stamp,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            cells: vec![Cell::default(); ROWS * STEPS],
            bpm: DEFAULT_BPM,
            bpm_stamp: Stamp::default(),
        }
    }
}

impl Pattern {
    pub fn is_valid(&self) -> bool {
        self.cells.len() == ROWS * STEPS && (MIN_BPM..=MAX_BPM).contains(&self.bpm)
    }

    pub fn cell(&self, row: usize, step: usize) -> Cell {
        self.cells[row * STEPS + step]
    }

    pub fn is_on(&self, row: usize, step: usize) -> bool {
        self.cell(row, step).on
    }

    /// Apply one remote or local cell write. Returns true if it changed state.
    pub fn apply_cell(&mut self, row: usize, step: usize, cell: Cell) -> bool {
        if row >= ROWS || step >= STEPS {
            return false;
        }
        let slot = &mut self.cells[row * STEPS + step];
        if cell.stamp > slot.stamp {
            let changed = slot.on != cell.on;
            *slot = cell;
            changed
        } else {
            false
        }
    }

    pub fn apply_bpm(&mut self, bpm: u16, stamp: Stamp) -> bool {
        if stamp > self.bpm_stamp && (MIN_BPM..=MAX_BPM).contains(&bpm) {
            let changed = self.bpm != bpm;
            self.bpm = bpm;
            self.bpm_stamp = stamp;
            changed
        } else {
            false
        }
    }

    /// Merge a full replica. Returns true if anything visible changed.
    pub fn merge(&mut self, other: &Pattern) -> bool {
        if !other.is_valid() {
            return false;
        }
        let mut changed = self.apply_bpm(other.bpm, other.bpm_stamp);
        for (i, cell) in other.cells.iter().enumerate() {
            changed |= self.apply_cell(i / STEPS, i % STEPS, *cell);
        }
        changed
    }

    /// Highest counter seen, so a rejoining node never reuses stamps.
    pub fn max_counter(&self) -> u64 {
        self.cells
            .iter()
            .map(|c| c.stamp.counter)
            .chain([self.bpm_stamp.counter])
            .max()
            .unwrap_or(0)
    }

    /// Compact `[row][step]` booleans for UIs.
    pub fn grid(&self) -> Vec<Vec<bool>> {
        (0..ROWS)
            .map(|r| (0..STEPS).map(|s| self.is_on(r, s)).collect())
            .collect()
    }
}

/// Short author tag used in stamps.
pub fn author_tag(id: &iroh_base::EndpointId) -> u64 {
    let b = id.as_bytes();
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Lamport clock for one author.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    counter: u64,
    author: u64,
}

impl Clock {
    pub fn new(author: u64) -> Self {
        Self { counter: 0, author }
    }

    pub fn tick(&mut self) -> Stamp {
        self.counter += 1;
        Stamp {
            counter: self.counter,
            author: self.author,
        }
    }

    pub fn observe(&mut self, counter: u64) {
        self.counter = self.counter.max(counter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(counter: u64, author: u64) -> Cell {
        Cell {
            on: true,
            stamp: Stamp { counter, author },
        }
    }

    fn off(counter: u64, author: u64) -> Cell {
        Cell {
            on: false,
            stamp: Stamp { counter, author },
        }
    }

    #[test]
    fn newer_stamp_wins_older_is_ignored() {
        let mut p = Pattern::default();
        assert!(p.apply_cell(0, 0, on(2, 1)));
        assert!(!p.apply_cell(0, 0, off(1, 1)), "stale write ignored");
        assert!(p.is_on(0, 0));
        assert!(p.apply_cell(0, 0, off(3, 1)));
        assert!(!p.is_on(0, 0));
    }

    #[test]
    fn concurrent_writes_tie_break_on_author() {
        let mut a = Pattern::default();
        let mut b = Pattern::default();
        a.apply_cell(1, 4, on(5, 10));
        a.apply_cell(1, 4, off(5, 20));
        b.apply_cell(1, 4, off(5, 20));
        b.apply_cell(1, 4, on(5, 10));
        assert_eq!(a, b);
        assert!(!a.is_on(1, 4), "author 20 > 10 wins");
    }

    #[test]
    fn merge_is_commutative_idempotent_and_converges() {
        let mut a = Pattern::default();
        let mut b = Pattern::default();
        a.apply_cell(0, 0, on(1, 1));
        a.apply_bpm(
            140,
            Stamp {
                counter: 2,
                author: 1,
            },
        );
        b.apply_cell(0, 0, off(3, 2));
        b.apply_cell(5, 15, on(1, 2));

        let mut ab = a.clone();
        ab.merge(&b);
        let mut ba = b.clone();
        ba.merge(&a);
        assert_eq!(ab, ba);
        assert!(!ab.merge(&b), "merging again changes nothing");
        assert!(!ab.is_on(0, 0) && ab.is_on(5, 15) && ab.bpm == 140);
    }

    #[test]
    fn invalid_input_is_rejected() {
        let mut p = Pattern::default();
        assert!(!p.apply_cell(ROWS, 0, on(1, 1)));
        assert!(!p.apply_cell(0, STEPS, on(1, 1)));
        assert!(!p.apply_bpm(
            999,
            Stamp {
                counter: 9,
                author: 1
            }
        ));
        let bad = Pattern {
            cells: vec![],
            ..Pattern::default()
        };
        assert!(!p.merge(&bad));
    }

    #[test]
    fn clock_never_goes_backwards() {
        let mut c = Clock::new(7);
        assert_eq!(c.tick().counter, 1);
        c.observe(41);
        assert_eq!(
            c.tick(),
            Stamp {
                counter: 42,
                author: 7
            }
        );
        c.observe(3);
        assert_eq!(c.tick().counter, 43);
    }

    #[test]
    fn full_state_fits_comfortably_in_one_gossip_message() {
        let mut p = Pattern::default();
        for i in 0..ROWS * STEPS {
            p.apply_cell(i / STEPS, i % STEPS, on(u32::MAX as u64, u64::MAX));
        }
        let bytes = postcard::to_stdvec(&p).unwrap();
        assert!(bytes.len() < 2048, "{} bytes", bytes.len());
    }
}
