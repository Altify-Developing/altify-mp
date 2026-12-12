//! Host and two joiners in one process over 127.0.0.1, through iroh with relay and lookups off
//! (the path must be direct), plus a joiner with the wrong pass that must get nowhere.

use altify_mp::client::Client;
use altify_mp::game::{host_pause_keeps_world_running, host_pause_setting};
use altify_mp::net::{NetConfig, Sim};
use altify_mp::proto::{Move, PlayerState};
use altify_mp::session::{Event, Role};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

const PASS: &str = "loopback pass 42";

/// Every socket in these tests is on 127.0.0.1 (`NetConfig::local_only`): nothing listens on the
/// network, so running them never makes Windows Firewall ask.
fn free_udp_port() -> u16 {
    // Tests run in parallel. Asking the OS for :0 and releasing it lets another test get the
    // same port before the host's LAN responder binds it, which makes a joiner's probe fail.
    // Hand out a different candidate each time, and only use one that is free right now.
    static NEXT: AtomicU16 = AtomicU16::new(41000);
    for _ in 0..10_000 {
        let port = NEXT.fetch_add(1, Ordering::Relaxed);
        if port >= 60_000 {
            break;
        }
        if std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free loopback port")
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

fn joined(l: &[Event]) -> bool {
    has(l, |e| matches!(e, Event::Ready { .. }))
}

/// A host and a joiner on a bad network (100 ms each way with 30 ms of jitter, 5 % loss): the
/// join works, chat arrives complete and in order, and movement keeps flowing with the lost
/// states simply missing (they travel as datagrams, so nothing waits for a retransmit).
#[test]
fn a_bad_network_loses_states_but_never_chat() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let mut host = Client::host("bad network pass", "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut bad = cfg.clone();
    bad.sim = Sim { lag_ms: 100, jitter_ms: 30, loss: 5.0 };
    let mut j = Client::join("bad network pass", "Laggy", "jason", &bad, lan_port, Some(addr)).expect("join");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut j], &mut logs, 30, |l| joined(&l[1])), "joined through the lag: {:?}", logs[1]);
    logs.iter_mut().for_each(Vec::clear);

    // 8 s of play: both send 20 states a second, the joiner chats once a second
    let t0 = Instant::now();
    let (mut sent, mut chats, mut next) = (0u32, 0u32, Instant::now());
    while t0.elapsed() < Duration::from_secs(8) {
        let now = Instant::now();
        if now >= next {
            next = now + Duration::from_millis(50);
            sent += 1;
            let st = PlayerState { pos: [sent as f32, 0.0, 0.0], health: 100, t: sent * 50, ..PlayerState::default() };
            j.set_state(st);
            host.set_state(st);
            if sent % 20 == 0 {
                chats += 1;
                // the session allows one chat a second with a burst of five
                j.chat(&format!("line {chats}")).unwrap();
            }
        }
        logs[0].extend(host.poll(now));
        logs[1].extend(j.poll(now));
        std::thread::sleep(Duration::from_millis(5));
    }
    run(&mut [&mut host, &mut j], &mut logs, 2, |_| false);

    let states = |l: &[Event]| l.iter().filter_map(|e| if let Event::State { state, .. } = e { Some(state.pos[0] as u32) } else { None }).collect::<Vec<_>>();
    // the host batches the newest state it has 20 times a second: a repeat is not a new state
    // (and a joiner with nothing new repeats its last state as a keepalive)
    let (mut at_host, mut at_joiner) = (states(&logs[0]), states(&logs[1]));
    at_host.dedup();
    at_joiner.dedup();
    for (who, got) in [("host", &at_host), ("joiner", &at_joiner)] {
        let n = got.len() as u32;
        assert!(n > sent * 80 / 100, "the {who} got most states: {n} of {sent}");
        assert!(n < sent, "the {who} missed the lost ones instead of waiting for them: {n} of {sent}");
        assert!(got.windows(2).all(|w| w[0] < w[1]), "the {who} never saw a state out of order: {:?}", got.windows(2).filter(|w| w[0] >= w[1]).collect::<Vec<_>>());
    }
    let lines: Vec<String> = logs[0].iter().filter_map(|e| if let Event::Chat { text, .. } = e { Some(text.clone()) } else { None }).collect();
    assert_eq!(lines, (1..=chats).map(|i| format!("line {i}")).collect::<Vec<_>>(), "every chat line, in order");
    let stats = j.sim_stats().expect("the simulated network is on");
    assert!(stats[1] > 0 && stats[3] > 0, "frames were lost both ways: {stats:?}");
    j.leave();
    host.leave();
}

/// The host vanishes without a goodbye: the joiner notices within the silence limit and says so;
/// a new host with the same pass on the same port takes the joiner back in.
#[test]
fn a_host_that_drops_is_noticed_and_can_be_rejoined() {
    let mut cfg = NetConfig::local_only();
    cfg.port = free_udp_port();
    let lan_port = free_udp_port();
    let pass = "host drop pass 7";
    let host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut host = host;
    let mut j = Client::join(pass, "Joe", "jason", &cfg, lan_port, Some(addr)).expect("join");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut j], &mut logs, 20, |l| joined(&l[1])));
    host.abandon();
    let t0 = Instant::now();
    let mut jl = vec![Vec::new()];
    assert!(run(&mut [&mut j], &mut jl, 20, |l| has(&l[0], |e| matches!(e, Event::Closed(_)))), "the joiner noticed");
    let Some(Event::Closed(why)) = jl[0].last() else { panic!() };
    assert!(why.contains("host"), "{why}");
    assert!(t0.elapsed() < Duration::from_secs(12), "within the silence limit: {:?}", t0.elapsed());
    assert!(has(&jl[0], |e| matches!(e, Event::Left { name, .. } if name == "Hosty")) || j.roster().len() <= 2);

    // the host is back (same pass, so the same node id and port): the joiner gets in again
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host again");
    assert_eq!(host.local_port(), addr.port(), "the port was free again");
    let mut j = Client::join(pass, "Joe", "jason", &cfg, lan_port, Some(addr)).expect("rejoin");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut j], &mut logs, 20, |l| joined(&l[1]) && has(&l[0], |e| matches!(e, Event::Joined(r) if r.name == "Joe"))), "rejoined: {:?}", logs[1]);
    j.leave();
    host.leave();
}

/// A kicked joiner is told why and its connection is closed; a flood of junk from a joiner
/// neither breaks the host nor the other players; the host leaving ends the party for everyone.
#[test]
fn kicks_floods_and_the_host_leaving() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "kick and flood 99";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut a = Client::join(pass, "Ann", "jason", &cfg, lan_port, Some(addr)).expect("a");
    let mut b = Client::join(pass, "Bob", "jason", &cfg, lan_port, Some(addr)).expect("b");
    let mut logs = vec![Vec::new(), Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut a, &mut b], &mut logs, 20, |l| joined(&l[1]) && joined(&l[2]) && has(&l[1], |e| matches!(e, Event::Joined(r) if r.name == "Bob"))));

    // Bob floods: junk down both lanes, far over any honest rate
    for i in 0..20_000u32 {
        let junk: Vec<u8> = (0..(40 + i % 200)).map(|k| (k as u8).wrapping_mul(31).wrapping_add(i as u8)).collect();
        b.send_raw(i % 2 == 0, &junk);
    }
    a.chat("still fine").unwrap();
    assert!(run(&mut [&mut host, &mut a, &mut b], &mut logs, 20, |l| has(&l[0], |e| matches!(e, Event::Chat { text, .. } if text == "still fine"))), "the host still serves Ann");
    assert!(host.refused() > 0, "junk was refused");
    assert!(host.refused() <= 20_000, "{}", host.refused());
    assert_eq!(host.roster().len(), 3);

    // kicked: told why, then the connection goes, and Ann sees Bob leave
    assert!(host.kick("bob").is_ok());
    assert!(run(&mut [&mut host, &mut a, &mut b], &mut logs, 15, |l| has(&l[2], |e| matches!(e, Event::Closed(w) if w.contains("kicked"))) && has(&l[1], |e| matches!(e, Event::Left { name, .. } if name == "Bob"))), "{:?}", logs[2]);
    assert!(host.kick("nobody").is_err());
    let t0 = Instant::now();
    while host.paths().len() > 1 && t0.elapsed() < Duration::from_secs(5) {
        run(&mut [&mut host, &mut a], &mut logs[..2], 1, |_| false);
    }
    assert_eq!(host.paths().len(), 1, "Bob's connection is closed: {:?}", host.paths());

    // the host leaves: the party ends for Ann with a plain reason
    host.leave();
    let mut al = vec![Vec::new()];
    assert!(run(&mut [&mut a], &mut al, 15, |l| has(&l[0], |e| matches!(e, Event::Closed(_)))));
    let Some(Event::Closed(why)) = al[0].last() else { panic!() };
    assert!(why.contains("the host closed the world") || why.contains("the host left"), "{why}");
}

/// A joiner that vanishes without a goodbye (a crashed game) gives its place back within the
/// silence limit: the host closes its connection, so the next joiner is not told "full".
#[test]
fn a_crashed_joiner_frees_its_place() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "crashed joiner 55";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut j = Client::join(pass, "Gone", "jason", &cfg, lan_port, Some(addr)).expect("join");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut j], &mut logs, 20, |l| joined(&l[1])));
    j.abandon();
    let t0 = Instant::now();
    let mut hl = vec![Vec::new()];
    assert!(run(&mut [&mut host], &mut hl, 20, |l| has(&l[0], |e| matches!(e, Event::Left { name, .. } if name == "Gone"))));
    while !host.paths().is_empty() && t0.elapsed() < Duration::from_secs(14) {
        run(&mut [&mut host], &mut hl, 1, |_| false);
    }
    assert!(host.paths().is_empty(), "its connection is closed, not kept until QUIC times out: {:?}", host.paths());
    assert!(t0.elapsed() < Duration::from_secs(14), "{:?}", t0.elapsed());
    host.leave();
}

/// A full party: the eighth joiner is told the party is full, and gets in once someone leaves.
#[test]
fn a_full_party_refuses_and_then_admits() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "full party pass 8";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut js: Vec<Client> = (1..=7).map(|i| Client::join(pass, &format!("J{i}"), "jason", &cfg, lan_port, Some(addr)).expect("join")).collect();
    let mut logs: Vec<Vec<Event>> = vec![Vec::new(); 8];
    {
        let mut all: Vec<&mut Client> = std::iter::once(&mut host).chain(js.iter_mut()).collect();
        assert!(run(&mut all, &mut logs, 40, |l| l[1..].iter().all(|x| joined(x))), "seven joined");
    }
    assert_eq!(host.roster().len(), 8);
    let mut late = Client::join(pass, "Late", "jason", &cfg, lan_port, Some(addr)).expect("starts");
    let mut ll = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut late, &mut host], &mut ll, 20, |l| has(&l[0], |e| matches!(e, Event::Closed(_)))));
    assert!(matches!(ll[0].last(), Some(Event::Closed(w)) if w == "the party is full (8 players)"), "{:?}", ll[0]);
    // one leaves: there is room
    js.pop().unwrap().leave();
    assert!(run(&mut [&mut host], &mut ll[1..], 10, |l| has(&l[0], |e| matches!(e, Event::Left { .. }))));
    let mut late = Client::join(pass, "Late", "jason", &cfg, lan_port, Some(addr)).expect("starts");
    let mut ll = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut late, &mut host], &mut ll, 20, |l| joined(&l[0])), "{:?}", ll[0]);
    late.leave();
    for mut j in js {
        j.leave();
    }
    host.leave();
}

/// A joiner whose build has another protocol number, end to end: it is told at once with both
/// numbers and who has to update, the host is told once per try, nobody crashes, the party stays
/// as it was, and the place the connection held is free again even when the joiner stays
/// connected.
#[test]
fn another_version_is_told_on_both_sides_and_takes_no_place() {
    use altify_mp::proto::{PARTY_CAP, VERSION};
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "version mismatch 4 5";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut ann = Client::join(pass, "Ann", "jason", &cfg, lan_port, Some(addr)).expect("ann");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut ann], &mut logs, 20, |l| joined(&l[1])));
    logs.iter_mut().for_each(Vec::clear);

    let notices = |l: &[Event]| l.iter().filter_map(|e| if let Event::Notice(n) = e { Some(n.clone()) } else { None }).collect::<Vec<_>>();
    // a newer build, then an older one; each stays connected after it was told (it never leaves)
    let mut lingering = Vec::new();
    for (theirs, told, host_told) in [
        (VERSION + 1, format!("version mismatch: the host runs protocol {VERSION}, you run {} (the host needs to update Altify MP)", VERSION + 1), format!("a player with another Altify MP version tried to join (protocol {}, yours is {VERSION}): update your Altify MP to play with them", VERSION + 1)),
        (VERSION - 1, format!("version mismatch: the host runs protocol {VERSION}, you run {} (update your Altify MP)", VERSION - 1), format!("a player with another Altify MP version tried to join (protocol {}, yours is {VERSION}): they need to update", VERSION - 1)),
    ] {
        let mut odd = Client::join(pass, "Odd", "jason", &cfg, lan_port, Some(addr)).expect("starts");
        odd.pretend_version(theirs);
        let t0 = Instant::now();
        let mut ol = vec![Vec::new(), Vec::new(), Vec::new()];
        let done = run(&mut [&mut odd, &mut host, &mut ann], &mut ol, 15, |l| has(&l[0], |e| matches!(e, Event::Closed(_))) && !notices(&l[1]).is_empty());
        assert!(done, "both were told: joiner {:?}, host {:?}", ol[0], notices(&ol[1]));
        // the host says hello every 2 s: told well before the 30 s of "no host answered"
        assert!(t0.elapsed() < Duration::from_secs(6), "{:?}", t0.elapsed());
        assert_eq!(ol[0].iter().filter_map(|e| if let Event::Closed(w) = e { Some(w.as_str()) } else { None }).collect::<Vec<_>>(), [told.as_str()], "the joiner's one message");
        assert!(!has(&ol[0], |e| matches!(e, Event::Ready { .. } | Event::Joined(_))), "it never got in: {:?}", ol[0]);
        // its connection is closed by the host although it is still there: the place is free
        let t0 = Instant::now();
        while host.paths().len() > 1 && t0.elapsed() < Duration::from_secs(5) {
            run(&mut [&mut odd, &mut host, &mut ann], &mut ol, 1, |_| false);
        }
        assert_eq!(host.paths().len(), 1, "only Ann holds a place: {:?}", host.paths());
        assert_eq!(notices(&ol[1]), [host_told], "the host's one notice");
        assert!(!has(&ol[1], |e| matches!(e, Event::Joined(_) | Event::Left { .. } | Event::Closed(_))), "the party did not change: {:?}", ol[1]);
        assert!(!has(&ol[2], |e| matches!(e, Event::Joined(_) | Event::Left { .. } | Event::Closed(_) | Event::Notice(_))), "Ann saw nothing of it: {:?}", ol[2]);
        assert_eq!(host.roster().len(), 2);
        lingering.push(odd);
    }
    // a joiner that tries again and again (the game tries 4 times) is one notice per try
    let mut tries = vec![Vec::new(), Vec::new(), Vec::new()];
    for n in 1..=3 {
        let mut odd = Client::join(pass, "Odd", "jason", &cfg, lan_port, Some(addr)).expect("starts");
        odd.pretend_version(VERSION + 1);
        tries[0].clear();
        assert!(run(&mut [&mut odd, &mut host, &mut ann], &mut tries, 15, |l| has(&l[0], |e| matches!(e, Event::Closed(_))) && notices(&l[1]).len() == n), "try {n}: {:?}", notices(&tries[1]));
        odd.leave();
    }
    run(&mut [&mut host, &mut ann], &mut tries[1..], 1, |_| false);
    assert_eq!(notices(&tries[1]).len(), 3);
    assert_eq!(host.roster().len(), 2);
    // the party still fills up to its cap with players of our version, and they talk
    let mut js: Vec<Client> = (0..PARTY_CAP - 2).map(|i| Client::join(pass, &format!("J{i}"), "jason", &cfg, lan_port, Some(addr)).expect("join")).collect();
    let mut logs: Vec<Vec<Event>> = vec![Vec::new(); PARTY_CAP];
    {
        let mut all: Vec<&mut Client> = [&mut host, &mut ann].into_iter().chain(js.iter_mut()).collect();
        assert!(run(&mut all, &mut logs, 40, |l| l[2..].iter().all(|x| joined(x))), "the party is full of good players: {:?}", host.paths());
    }
    assert_eq!(host.roster().len(), PARTY_CAP);
    js[0].chat("all here").unwrap();
    assert!(run(&mut [&mut host, &mut ann, &mut js[0]], &mut logs[..3], 10, |l| has(&l[1], |e| matches!(e, Event::Chat { text, .. } if text == "all here"))));
    for mut c in lingering.into_iter().chain(js) {
        c.leave();
    }
    ann.leave();
    host.leave();
}

/// Players leave and others dial in the same moment, round after round: the places change hands,
/// every newcomer gets in, and everyone ends up seeing everyone (a place reported gone after its
/// next holder was reported present would leave that newcomer unanswered and unseen).
#[test]
fn places_change_hands_without_losing_a_newcomer() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "changing places 6";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    const N: usize = 5;
    let dial = |round: usize| (0..N).map(|i| Client::join(pass, &format!("R{round}J{i}"), "jason", &cfg, lan_port, Some(addr)).expect("join")).collect::<Vec<Client>>();
    let mut js = dial(0);
    for round in 1..=4 {
        let mut logs: Vec<Vec<Event>> = vec![Vec::new(); N + 1];
        {
            let mut all: Vec<&mut Client> = std::iter::once(&mut host).chain(js.iter_mut()).collect();
            let ok = run(&mut all, &mut logs, 30, |l| l[1..].iter().all(|x| joined(x)));
            assert!(ok, "round {round}: everyone of the last round got in: {:?}", logs[1..].iter().filter(|l| !joined(l)).collect::<Vec<_>>());
            // and sees the whole party
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(10) && !all.iter().all(|c| c.roster().len() == N + 1) {
                run(&mut all, &mut logs, 1, |_| false);
            }
            assert!(all.iter().all(|c| c.roster().len() == N + 1), "round {round}: rosters {:?}", all.iter().map(|c| c.roster().len()).collect::<Vec<_>>());
        }
        // they all leave at once while the next ones dial
        let leaving = std::mem::take(&mut js);
        std::thread::scope(|s| {
            for mut c in leaving {
                s.spawn(move || c.leave());
            }
            js = dial(round);
        });
    }
    for mut c in js {
        c.leave();
    }
    host.leave();
}

/// The pause gate is driven by the real connected-peer count, not a guessed one. The native
/// pause calls themselves still need the game; this test proves the host/peer/opt-out input.
#[test]
fn a_live_peer_is_what_allows_host_pause() {
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "live pause peer 31";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut friend = Client::join(pass, "Friend", "jason", &cfg, lan_port, Some(addr)).expect("join");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(
        run(&mut [&mut host, &mut friend], &mut logs, 20, |l| joined(&l[1]) && has(&l[0], |e| matches!(e, Event::Joined(r) if r.name == "Friend"))),
        "the peer is live: {:?}",
        logs
    );
    assert_eq!(host.roster().len(), 2);
    let peers = host.roster().len() - 1;
    assert!(host_pause_keeps_world_running(Some(Role::Host), peers, host_pause_setting(None)));
    assert!(!host_pause_keeps_world_running(Some(Role::Host), peers, host_pause_setting(Some("0"))));
    assert!(!host_pause_keeps_world_running(Some(Role::Joiner), peers, true));

    friend.leave();
    let mut host_log = vec![Vec::new()];
    assert!(
        run(&mut [&mut host], &mut host_log, 10, |l| has(&l[0], |e| matches!(e, Event::Left { .. }))),
        "the host saw the peer leave: {:?}",
        host_log[0]
    );
    assert_eq!(host.roster().len(), 1);
    assert!(!host_pause_keeps_world_running(Some(Role::Host), host.roster().len() - 1, true));
    host.leave();
}

/// The dev link over a real connection: a note and a chunked diagnostic snapshot, host to joiner
/// and joiner to host, each part whole and in order, each from the right slot.
#[test]
fn dev_notes_and_snapshots_go_both_ways() {
    use altify_mp::devlink::chunk;
    use altify_mp::proto::{DEV_ALL, DevKind, MAX_DEV, MAX_DEV_PARTS};
    let cfg = NetConfig::local_only();
    let lan_port = free_udp_port();
    let pass = "dev link pass 77";
    let mut host = Client::host(pass, "Hosty", "jason", &cfg, lan_port).expect("host");
    let addr: SocketAddr = format!("127.0.0.1:{}", host.local_port()).parse().unwrap();
    let mut friend = Client::join(pass, "Friend", "jason", &cfg, lan_port, Some(addr)).expect("join");
    let mut logs = vec![Vec::new(), Vec::new()];
    assert!(run(&mut [&mut host, &mut friend], &mut logs, 20, |l| joined(&l[1]) && has(&l[0], |e| matches!(e, Event::Joined(_)))), "in: {logs:?}");
    let dev_of = |l: &[Event]| -> Vec<(String, altify_mp::proto::Dev)> { l.iter().filter_map(|e| if let Event::Dev { name, dev } = e { Some((name.clone(), dev.clone())) } else { None }).collect() };
    let (hslot, fslot) = (host.session().me().unwrap(), friend.session().me().unwrap());

    // notes both ways
    host.dev(DEV_ALL, DevKind::Note, 1, 0, 1, "from the host").unwrap();
    friend.dev(DEV_ALL, DevKind::Note, 1, 0, 1, "from the friend").unwrap();
    // a snapshot each way, in parts (the asker's slot as the address)
    let snapshot = (0..300).map(|i| format!("line {i}: link direct rtt 1 ms {}", "é".repeat(10))).collect::<Vec<_>>().join("\n");
    let parts = chunk(&snapshot, MAX_DEV, usize::from(MAX_DEV_PARTS));
    assert!(parts.len() > 2);
    for (i, p) in parts.iter().enumerate() {
        host.dev(fslot, DevKind::Diag, 5, i as u8, parts.len() as u8, p).unwrap();
        friend.dev(hslot, DevKind::Diag, 6, i as u8, parts.len() as u8, p).unwrap();
    }
    let mut logs = vec![Vec::new(), Vec::new()];
    let want = 1 + parts.len();
    assert!(run(&mut [&mut host, &mut friend], &mut logs, 20, |l| dev_of(&l[0]).len() >= want && dev_of(&l[1]).len() >= want), "dev link: {logs:?}");
    for (got, from, name, id) in [(dev_of(&logs[0]), fslot, "Friend", 6), (dev_of(&logs[1]), hslot, "Hosty", 5)] {
        assert_eq!(got.len(), want);
        assert!(got.iter().all(|(n, d)| n == name && d.from == from));
        let note = got.iter().find(|(_, d)| d.kind == DevKind::Note).unwrap();
        assert!(note.1.text.starts_with("from the"));
        let diag: Vec<_> = got.iter().filter(|(_, d)| d.kind == DevKind::Diag).map(|(_, d)| d.clone()).collect();
        assert_eq!(diag.len(), parts.len());
        assert!(diag.iter().enumerate().all(|(i, d)| d.part as usize == i && d.id == id && d.parts as usize == parts.len()), "in order");
        assert_eq!(diag.iter().map(|d| d.text.as_str()).collect::<Vec<_>>().join("\n"), snapshot, "nothing lost");
    }
    friend.leave();
    host.leave();
}
