//! Native jam peer. Join a browser jam from the terminal, watch the pattern,
//! or add a drum bot that edits the groove now and then.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::{Parser, Subcommand};
use iroh::{Endpoint, endpoint::presets};
use jam_core::{
    Jam, JamEvent, JamTicket,
    state::{ROW_NAMES, ROWS, STEPS},
};

#[derive(Parser)]
#[command(about = "Terminal peer for iroh-jam")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
    /// Display name shown to other peers.
    #[arg(long, global = true, default_value = "terminal")]
    name: String,
    /// Toggle a random cell every few seconds.
    #[arg(long, global = true)]
    bot: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a new jam and print its ticket.
    Create,
    /// Join an existing jam.
    Join { ticket: JamTicket },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let ticket = match cli.cmd {
        Cmd::Create => None,
        Cmd::Join { ticket } => Some(ticket),
    };
    let endpoint = Endpoint::bind(presets::N0).await?;
    endpoint.online().await;
    let (jam, mut events) = Jam::start(endpoint, ticket).await?;
    jam.set_name(&cli.name).await?;

    let t = jam.ticket();
    println!("ticket: {t}\n");
    println!("open in a browser: http://localhost:8080/#{t}\n");

    let mut bot = tokio::time::interval(Duration::from_secs(3));
    let mut rng = Rng::seeded();
    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(JamEvent::Pattern { grid, bpm }) => print_grid(&grid, bpm),
                Some(JamEvent::Hit { row, peer }) => println!("♪ {peer} hit {}", ROW_NAMES[row as usize]),
                Some(JamEvent::PeerUp { peer }) => println!("+ {peer} connected"),
                Some(JamEvent::PeerDown { peer }) => println!("- {peer} left"),
                Some(JamEvent::Name { peer, name }) => println!("  {peer} is {name}"),
                None => break,
            },
            _ = bot.tick(), if cli.bot => {
                let (row, step) = (rng.below(ROWS), rng.below(STEPS));
                jam.toggle(row, step).await?;
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    jam.shutdown().await
}

fn print_grid(grid: &[Vec<bool>], bpm: u16) {
    println!("── {bpm} bpm ──────────────────────────");
    for (r, row) in grid.iter().enumerate() {
        let cells: String = row
            .iter()
            .enumerate()
            .map(|(s, &on)| match (on, s % 4 == 0) {
                (true, _) => '■',
                (false, true) => '┆',
                (false, false) => '·',
            })
            .collect();
        println!("{:>9} {cells}", ROW_NAMES[r]);
    }
}

/// xorshift, enough for a drum bot (no `rand` dependency).
struct Rng(u64);

impl Rng {
    fn seeded() -> Self {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        Self(t | 1)
    }
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}
