//! Host and two joiners in one process over 127.0.0.1, through iroh with relay and lookups off
//! (the path must be direct), plus a joiner with the wrong pass that must get nowhere.

use altify_mp::client::Client;
use altify_mp::net::NetConfig;
use altify_mp::proto::{Move, PlayerState};
use altify_mp::session::Event;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const PASS: &str = "loopback pass 42";

fn free_udp_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Polls everyone until `done` says so or the time runs out; every event per client.
fn run(cs: &mut [&mut Client], logs: &mut [Vec<Event>], secs: u64, mut done: impl FnMut(&[Vec<Event>]) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for (c, l) in cs.iter_mut().zip(logs.iter_mut()) {
            l.extend(c.poll(Instant::now()));
        }
        if done(logs) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn has(l: &[Event], f: impl Fn(&Event) -> bool) -> bool {
    l.iter().any(f)
}

#[test]
fn host_and_two_joiners_direct_and_a_wrong_pass() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let mut host = Client::host(PASS, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();

    // joiner A types the address; joiner B finds the host with the LAN probe
    let mut a = Client::join(PASS, "Ann", "lucia", &cfg, lan_port, Some(addr)).expect("join a");
    let mut b = Client::join(PASS, "Bob", "jason", &cfg, lan_port, None).expect("join b");
    assert_eq!(a.found_by, "typed address");
    assert_eq!(b.found_by, "LAN / VPN");

    let mut logs = vec![Vec::new(), Vec::new(), Vec::new()];
    let ok = run(&mut [&mut host, &mut a, &mut b], &mut logs, 20, |l| {
        has(&l[1], |e| matches!(e, Event::Ready { .. })) && has(&l[2], |e| matches!(e, Event::Ready { .. })) && l[0].iter().filter(|e| matches!(e, Event::Joined(_))).count() == 2
    });
    assert!(ok, "both joined: {logs:?}");
    assert!(has(&logs[2], |e| matches!(e, Event::Joined(r) if r.name == "Ann")), "Bob sees Ann");
    assert_eq!(host.roster().len(), 3);

    // chat and state, both ways through the host
    a.chat("hello world").unwrap();
    let st = PlayerState { pos: [10.0, 20.0, 30.0], heading: 45.0, mv: Move::Run, health: 175, ..PlayerState::default() };
    let hs = PlayerState { health: 111, ..PlayerState::default() };
    let ok = run(&mut [&mut host, &mut a, &mut b], &mut logs, 10, |l| {
        has(&l[0], |e| matches!(e, Event::Chat { text, .. } if text == "hello world"))
            && has(&l[2], |e| matches!(e, Event::Chat { name, text, .. } if name == "Ann" && text == "hello world"))
            && has(&l[2], |e| matches!(e, Event::State { state, .. } if state.health == 175 && state.mv == Move::Run))
            && has(&l[1], |e| matches!(e, Event::State { slot: 0, state } if state.health == 111))
    });
    // states are sent each poll round here (the game sends at 20 Hz)
    if !ok {
        for _ in 0..50 {
            a.set_state(st);
            host.set_state(hs);
            if run(&mut [&mut host, &mut a, &mut b], &mut logs, 1, |l| {
                has(&l[2], |e| matches!(e, Event::State { state, .. } if state.health == 175 && state.mv == Move::Run)) && has(&l[1], |e| matches!(e, Event::State { slot: 0, state } if state.health == 111)) && has(&l[2], |e| matches!(e, Event::Chat { text, .. } if text == "hello world"))
            }) {
                break;
            }
        }
    }
    assert!(has(&logs[2], |e| matches!(e, Event::Chat { name, text, .. } if name == "Ann" && text == "hello world")), "chat relayed: {:?}", logs[2]);
    assert!(has(&logs[2], |e| matches!(e, Event::State { state, .. } if state.health == 175)), "Ann's state reached Bob");
    assert!(has(&logs[1], |e| matches!(e, Event::State { slot: 0, state } if state.health == 111)), "the host's state reached Ann");

    // skins
    b.set_skin("lucia").unwrap();
    assert!(run(&mut [&mut host, &mut a, &mut b], &mut logs, 10, |l| has(&l[1], |e| matches!(e, Event::Skin { model, .. } if model == "lucia"))));

    // relay and lookups are off: every path is direct
    assert!(host.paths().values().all(|p| *p == "direct"), "{:?}", host.paths());
    assert_eq!(a.paths().get(&0), Some(&"direct"));

    // the wrong pass dials another node id at the same address: refused, never joins
    let mut w = Client::join("not the pass!", "Eve", "jason", &cfg, lan_port, Some(addr)).expect("starts");
    let mut wl = vec![Vec::new(), Vec::new()];
    let closed = run(&mut [&mut w, &mut host], &mut wl, 15, |l| has(&l[0], |e| matches!(e, Event::Closed(_))));
    assert!(closed, "the wrong pass gives up: {:?}", wl[0]);
    assert!(!has(&wl[0], |e| matches!(e, Event::Ready { .. })));
    assert!(!has(&wl[1], |e| matches!(e, Event::Joined(_))), "the host took nobody in");
    assert_eq!(host.roster().len(), 3);

    // leaving
    b.leave();
    assert!(run(&mut [&mut host, &mut a], &mut logs[..2], 10, |l| has(&l[0], |e| matches!(e, Event::Left { .. })) && has(&l[1], |e| matches!(e, Event::Left { .. }))));
    a.leave();
    host.leave();
}
