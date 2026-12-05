//! Two real iroh-gossip peers on localhost (relays disabled, no internet)
//! converge on the same pattern, tempo and names.

use std::time::{Duration, Instant};

use iroh::{Endpoint, RelayMode, endpoint::presets};
use jam_core::{Jam, JamEvent};
use tokio::sync::mpsc::UnboundedReceiver;

async fn local_endpoint() -> Endpoint {
    let ep = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        // Loopback only: no internet needed, and the macOS application
        // firewall (which filters LAN traffic for new binaries) stays out of it.
        .bind_addr(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::LOCALHOST,
            0,
        ))
        .unwrap()
        .bind()
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while ep.addr().ip_addrs().next().is_none() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    ep
}

/// Wait for an event matching `pred`, skipping others.
async fn expect(
    rx: &mut UnboundedReceiver<JamEvent>,
    what: &str,
    pred: impl Fn(&JamEvent) -> bool,
) {
    let res = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let ev = rx.recv().await.expect("event stream closed");
            if pred(&ev) {
                return;
            }
        }
    })
    .await;
    assert!(res.is_ok(), "timed out waiting for {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn peers_converge_and_late_joiner_catches_up() {
    let (a, mut a_rx) = Jam::start(local_endpoint().await, None).await.unwrap();

    // A edits *before* anyone joins: B must catch up via the State sync.
    a.toggle(0, 0).await.unwrap();
    a.toggle(0, 8).await.unwrap();
    a.set_name("alice").await.unwrap();

    let (b, mut b_rx) = Jam::start(local_endpoint().await, Some(a.ticket()))
        .await
        .unwrap();
    expect(&mut b_rx, "B neighbour up", |e| {
        matches!(e, JamEvent::PeerUp { .. })
    })
    .await;
    expect(
        &mut b_rx,
        "B catches up",
        |e| matches!(e, JamEvent::Pattern { grid, .. } if grid[0][0] && grid[0][8]),
    )
    .await;
    expect(
        &mut b_rx,
        "B learns A's name",
        |e| matches!(e, JamEvent::Name { name, .. } if name == "alice"),
    )
    .await;

    // Live edits in both directions.
    b.toggle(1, 4).await.unwrap();
    expect(
        &mut a_rx,
        "A sees B's snare",
        |e| matches!(e, JamEvent::Pattern { grid, .. } if grid[1][4]),
    )
    .await;
    a.set_bpm(140).await.unwrap();
    expect(&mut b_rx, "B gets tempo", |e| {
        matches!(e, JamEvent::Pattern { bpm: 140, .. })
    })
    .await;
    b.hit(5).await.unwrap();
    expect(&mut a_rx, "A hears B's pad", |e| {
        matches!(e, JamEvent::Hit { row: 5, .. })
    })
    .await;

    assert_eq!(a.pattern(), b.pattern(), "replicas identical");

    a.shutdown().await.unwrap();
    b.shutdown().await.unwrap();
}
