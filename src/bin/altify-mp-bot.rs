// Altify MP bot (GPL-3.0-or-later): a headless player for testing, no game. Uses the plugin's own
// client, session and network code.
//
//   altify-mp-bot join <pass> [options]          one bot joins
//   altify-mp-bot swarm <pass> <n> [options]     n bots join (threads)
//   altify-mp-bot host <pass> [options]          hosts a fake world (clock, weather, peds)
//
// options:
//   --addr ip[:port]   dial this address (skips discovery)
//   --name NAME        bot name (swarm: NAME1, NAME2...)
//   --script S         person | circle | run | follow | stand | chatty | rejoin | all (default all)
//                      person: walks 25 to 45 m routes, stops, looks around, runs at times
//                      (BOT_EMOTE=<action> plays an action now and then)
//                      stand: stands 3 m from the host (BOT_EMOTES=a,b,c plays them in turn,
//                      BOT_AIM=dx,dy,dz aims, BOT_FIRE=1 fires, BOT_RIDE_CYCLE=N gets in and out,
//                      BOT_DRIVE_CYCLE=N with --drive: in the car N s, out of it N s)
//                      any script: BOT_FLY=height,period leaves the ground half of every period
//   --secs N           stop after N seconds (default 600)
//   --local            relay and internet lookups off (LAN / loopback only)
//   --port P           host: the UDP port (default 27015)
//   --lan-port P       the LAN probe port (default 27016)
//   --no-lan           no LAN probe, no mDNS: internet lookups only
//   --relay-only       no direct paths: through an iroh relay only
//   --drive KEY        report driving a vehicle of this model key (hex)
//   --lag MS           a bad network on purpose: every frame this bot sends or receives is held
//   --jitter MS        MS (one way, so the round trip is twice that), plus up to the jitter,
//   --loss PCT         and PCT percent are lost (datagrams gone, reliable frames a retransmit late)
//                      script drive: drives a winding 25 m/s loop (needs --drive KEY)

use altify_mp::client::{Client, parse_addr};
use altify_mp::net::NetConfig;
use altify_mp::proto::{EntPed, EntVeh, Move, NO_DRIVER, PlayerState};
use altify_mp::session::Event;
use altify_mp::ws_api::joaat;
use std::time::{Duration, Instant};

const SOLDIER: u64 = 0x3fdc_a8bf_d9f8_00ae;
const SKINS: [&str; 2] = ["jason", "3fdca8bfd9f800ae"];
const LINES: [&str; 5] = ["hi from a bot", "anyone there?", "walking in circles, as one does", "nice weather", "brb"];

#[derive(Clone)]
struct Opts {
    pass: String,
    addr: Option<std::net::SocketAddr>,
    name: String,
    script: String,
    secs: u64,
    cfg: NetConfig,
    lan_port: u16,
    /// Report driving this vehicle model (player vehicle tests).
    drive: u64,
}

fn log(who: &str, t0: Instant, msg: &str) {
    println!("[{:7.2}] {who}: {msg}", t0.elapsed().as_secs_f32());
}

fn args() -> (String, Opts, usize) {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 2 {
        eprintln!("usage: altify-mp-bot join|swarm|host <pass> [n] [--addr ip[:port]] [--name N] [--script S] [--secs N] [--local] [--port P] [--lan-port P]");
        std::process::exit(2);
    }
    let mode = a[0].clone();
    let mut o = Opts { pass: a[1].clone(), addr: None, name: "Bot".into(), script: "all".into(), secs: 600, cfg: NetConfig::default(), lan_port: altify_mp::lan::LAN_PORT, drive: 0 };
    let mut n = 1;
    let mut i = 2;
    // the simulated network is kept apart: --local replaces the rest of the config
    let mut sim = altify_mp::net::Sim::default();
    if mode == "swarm" {
        n = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(3);
        i = 3;
    }
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--addr" => o.addr = Some(parse_addr(&v).unwrap_or_else(|e| panic!("{e}"))),
            "--name" => o.name = v,
            "--script" => o.script = v,
            "--secs" => o.secs = v.parse().unwrap_or(600),
            "--port" => o.cfg.port = v.parse().unwrap_or(27015),
            "--lan-port" => o.lan_port = v.parse().unwrap_or(27016),
            "--no-lan" => {
                // no LAN probe and no mDNS: the host must be found through the internet lookups
                o.cfg.lan = false;
                o.cfg.mdns = false;
                i += 1;
                continue;
            }
            "--relay-only" => {
                o.cfg.relay_only = true;
                o.cfg.lan = false;
                o.cfg.mdns = false;
                i += 1;
                continue;
            }
            "--drive" => o.drive = u64::from_str_radix(&v, 16).unwrap_or(0),
            "--lag" => sim.lag_ms = v.parse().unwrap_or(0),
            "--jitter" => sim.jitter_ms = v.parse().unwrap_or(0),
            "--loss" => sim.loss = v.parse().unwrap_or(0.0),
            "--local" => {
                let port = o.cfg.port;
                o.cfg = NetConfig::local_only();
                o.cfg.port = port;
                i += 1;
                continue;
            }
            x => panic!("unknown option {x}"),
        }
        i += 2;
    }
    o.cfg.sim = sim;
    (mode, o, n)
}

fn main() {
    let (mode, o, n) = args();
    let t0 = Instant::now();
    // what a soak is compared by: round 24 walked 25 to 45 m legs where round 19 walked 6 to 14
    if o.script == "person" || o.script == "all" {
        let (lo, hi) = route();
        let speed = std::env::var("BOT_SPEED").unwrap_or_else(|_| "1.5 or 4.5".into());
        log(&o.name, t0, &format!("walkers: legs {lo} to {hi} m, at most {hi} m from the centre, {speed} m/s"));
    }
    match mode.as_str() {
        "join" => joiner(o, 0, t0),
        "swarm" => {
            let hs: Vec<_> = (1..=n)
                .map(|i| {
                    let mut o = o.clone();
                    o.name = format!("{}{i}", o.name);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(400 * i as u64));
                        joiner(o, i, t0)
                    })
                })
                .collect();
            for h in hs {
                let _ = h.join();
            }
        }
        "host" => host(o, t0),
        m => panic!("unknown mode {m}"),
    }
}

fn connect(o: &Opts, t0: Instant) -> Option<Client> {
    // BOT_MODELS=a,b,c: the model each bot of a swarm says it plays, in turn (model tests)
    let models: Vec<String> = std::env::var("BOT_MODELS").map(|v| v.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect()).unwrap_or_default();
    let k = BOT_K.with(|c| c.get()).max(1) - 1;
    let model = if models.is_empty() { "jason" } else { models[k % models.len()].as_str() };
    match Client::join(&o.pass, &o.name, model, &o.cfg, o.lan_port, o.addr) {
        Ok(mut c) => {
            // BOT_LOOK=<look>: the sizes and clothes the bot says it has (look tests)
            if let Ok(l) = std::env::var("BOT_LOOK") {
                c.set_look(&l);
            }
            log(&o.name, t0, &format!("dialing ({})", c.found_by));
            Some(c)
        }
        Err(e) => {
            log(&o.name, t0, &format!("could not join: {e}"));
            None
        }
    }
}

/// A heading in degrees for a velocity (0 = north, counter-clockwise, as the game's).
fn heading_of(v: [f32; 3]) -> f32 {
    (-v[0]).atan2(v[1]).to_degrees().rem_euclid(360.0)
}

/// How far (m) a walker's legs go, and how far from its centre it may get: BOT_ROUTE=min,max
/// (tests that keep the walker in a camera's view, or on an open lot), else 25 to 45 m.
fn route() -> (f32, f32) {
    std::env::var("BOT_ROUTE").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?)))).unwrap_or((25.0, 45.0))
}

/// A walker that behaves like a person: walks (sometimes runs) 25 to 45 m to a point, stops a
/// few seconds, looks around, goes on; now and then an emote.
struct Person {
    pos: [f32; 3],
    target: Option<[f32; 3]>,
    speed: f32,
    heading: f32,
    rest_until: Instant,
    look_to: f32,
    seed: u64,
}

impl Person {
    fn new(at: [f32; 3], k: usize) -> Self {
        Person { pos: at, target: None, speed: 0.0, heading: 0.0, rest_until: Instant::now(), look_to: 0.0, seed: 0x9e37_79b9_7f4a_7c15 ^ (k as u64 * 7919 + 1) }
    }
    fn rand(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % 10_000) as f32 / 10_000.0
    }
    /// One step of `dt` s around `centre`: (position, velocity, move state, heading, emote now).
    fn step(&mut self, centre: [f32; 3], dt: f32, now: Instant) -> ([f32; 3], [f32; 3], Move, f32, bool) {
        if let Some(t) = self.target {
            let (dx, dy) = (t[0] - self.pos[0], t[1] - self.pos[1]);
            let d = dx.hypot(dy);
            if d < 0.3 {
                self.target = None;
                self.rest_until = now + Duration::from_secs_f32(2.0 + self.rand() * 2.0);
                self.look_to = (self.heading + 60.0 + self.rand() * 240.0).rem_euclid(360.0);
                let emote = self.rand() < 0.25;
                return (self.pos, [0.0; 3], Move::Idle, self.heading, emote);
            }
            let step = (self.speed * dt).min(d);
            let v = [dx / d * self.speed, dy / d * self.speed, 0.0];
            self.pos = [self.pos[0] + dx / d * step, self.pos[1] + dy / d * step, centre[2]];
            self.heading = heading_of(v);
            return (self.pos, v, Move::from_speed(self.speed), self.heading, false);
        }
        if now < self.rest_until {
            // standing: turn slowly to look around
            let d = (self.look_to - self.heading + 540.0).rem_euclid(360.0) - 180.0;
            self.heading = (self.heading + d.clamp(-90.0 * dt, 90.0 * dt)).rem_euclid(360.0);
            return (self.pos, [0.0; 3], Move::Idle, self.heading, false);
        }
        // the next point: 25 to 45 m away, kept within 45 m of the centre
        let a = self.rand() * std::f32::consts::TAU;
        let (lo, hi) = route();
        let r = lo + self.rand() * (hi - lo);
        let mut t = [self.pos[0] + r * a.cos(), self.pos[1] + r * a.sin(), centre[2]];
        let (cx, cy) = (t[0] - centre[0], t[1] - centre[1]);
        let cd = cx.hypot(cy);
        if cd > hi {
            t = [centre[0] + cx / cd * hi, centre[1] + cy / cd * hi, centre[2]];
        }
        self.target = Some(t);
        let fixed = std::env::var("BOT_SPEED").ok().and_then(|v| v.parse::<f32>().ok());
        self.speed = fixed.unwrap_or(if self.rand() < 0.3 { 4.5 } else { 1.5 });
        (self.pos, [0.0; 3], Move::Idle, self.heading, false)
    }
}

fn joiner(o: Opts, k: usize, t0: Instant) {
    BOT_K.with(|c| c.set(k));
    let end = t0 + Duration::from_secs(o.secs);
    let Some(mut c) = connect(&o, t0) else { return };
    let mut host_pos: Option<[f32; 3]> = None;
    let mut host_air: Option<bool> = None;
    let mut centre: Option<[f32; 3]> = None;
    let mut centre_default = false;
    let (mut last_state, mut last_chat, mut last_skin) = (Instant::now(), Instant::now(), Instant::now());
    let mut joined_at: Option<Instant> = None;
    let mut person: Option<Person> = None;
    let mut host_weapon = 0u32;
    let mut last_hit = Instant::now();
    let emote = std::env::var("BOT_EMOTE").unwrap_or_default();
    let mut emote_n: Option<usize> = None;
    let mut skin = 0;
    let phase = k as f32 * 0.7;
    let mut stats = (0u32, 0u32);
    // the host's mirrored world: ids seen, a sample vehicle model, when last logged
    let (mut peds, mut vehs) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    let mut veh_model = 0u64;
    let mut drivers = std::collections::HashSet::new();
    let mut paints = std::collections::HashMap::new();
    let mut car_asked = false;
    let mut last_ents = Instant::now();
    // BOT_MIRROR_LOG=1: each mirrored person or car appearing and being removed, with its
    // distance; the counts (and churn: removed and back within 10 s) go in the 30 s lines anyway
    let mirror_log = std::env::var("BOT_MIRROR_LOG").is_ok_and(|v| !v.is_empty() && v != "0");
    let mut presence = altify_mp::mirror::Presence::default();
    let show = |ch: altify_mp::mirror::Change, me: Option<[f32; 3]>| {
        use altify_mp::mirror::Change;
        let (verb, key, pos, back) = match ch {
            Change::Added { key, pos, gone_for } => ("appears", key, pos, gone_for.filter(|d| *d <= altify_mp::mirror::CHURN_WINDOW)),
            Change::Removed { key, pos } => ("removed", key, pos, None),
        };
        let dist = me.map_or("?".to_string(), |m| format!("{:.1}", (pos[0] - m[0]).hypot(pos[1] - m[1])));
        let churn = back.map_or(String::new(), |d| format!(", churn: back after {:.1} s", d.as_secs_f32()));
        format!("mirror {verb}: {} {} at {dist} m{churn}", if key.veh { "car" } else { "person" }, key.id)
    };
    while Instant::now() < end {
        let now = Instant::now();
        for e in c.poll(now) {
            match e {
                Event::Ready { slot } => {
                    joined_at = Some(now);
                    log(&o.name, t0, &format!("in the world as #{slot} after {:.2} s, paths {:?} rtt {:?} ms", now.duration_since(t0).as_secs_f32(), c.paths(), c.rtts()));
                }
                Event::State { slot: 0, state } => {
                    if host_pos.is_none() {
                        log(&o.name, t0, &format!("host state: health {} outfit {:08x} vehicle {:016x}", state.health, state.outfit, state.vehicle));
                    }
                    host_pos = Some(state.pos);
                    // the host's in the air flag as it comes in (flight and jump tests)
                    if host_air != Some(state.air) {
                        host_air = Some(state.air);
                        log(&o.name, t0, &format!("host in the air {} at {:?}", state.air, state.pos));
                    }
                    if state.weapon != host_weapon {
                        host_weapon = state.weapon;
                        log(&o.name, t0, &format!("host weapon {:08x}", state.weapon));
                    }
                    stats.0 += 1;
                }
                Event::State { .. } => stats.0 += 1,
                Event::Chat { name, text, .. } => log(&o.name, t0, &format!("chat {name}: {text}")),
                Event::Joined(r) => log(&o.name, t0, &format!("{} joined ({})", r.name, r.model)),
                Event::Left { name, .. } => log(&o.name, t0, &format!("{name} left")),
                Event::Hurt { by, amount, .. } => log(&o.name, t0, &format!("hit by #{by} for {amount}")),
                Event::Skin { slot, model } => log(&o.name, t0, &format!("skin of #{slot}: {model}")),
                Event::Anim { slot, name } => log(&o.name, t0, &format!("action of #{slot}: {name:?}")),
                Event::Look { slot, look } => log(&o.name, t0, &format!("look of #{slot}: {} ({} bytes)", &look[..look.len().min(60)], look.len())),
                Event::World { hour, minute, weather, .. } => {
                    if stats.1.is_multiple_of(30) {
                        log(&o.name, t0, &format!("world {hour:02}:{minute:02} weather {weather:08x}"));
                    }
                    stats.1 += 1;
                }
                Event::Peds(_, v) => {
                    peds.extend(v.iter().map(|p| p.id));
                    let me = c.session().own().map(|s| s.pos);
                    for p in &v {
                        if let Some(ch) = presence.seen(altify_mp::mirror::Key { veh: false, id: p.id }, p.model, p.pos, now)
                            && mirror_log
                        {
                            log(&o.name, t0, &show(ch, me));
                        }
                    }
                }
                Event::Interest { peds: mp, vehs: mv } => {
                    let me = c.session().own().map(|s| s.pos);
                    for ch in presence.mask(altify_mp::mirror::Mask { peds: mp, vehs: mv }, now) {
                        if mirror_log {
                            log(&o.name, t0, &show(ch, me));
                        }
                    }
                }
                Event::Vehs(_, v) => {
                    vehs.extend(v.iter().map(|p| p.id));
                    let me = c.session().own().map(|s| s.pos);
                    for p in &v {
                        if let Some(ch) = presence.seen(altify_mp::mirror::Key { veh: true, id: p.id }, p.model, p.pos, now)
                            && mirror_log
                        {
                            log(&o.name, t0, &show(ch, me));
                        }
                    }
                    // BOT_RIDE_MODEL=<model key>: ride the first streamed car of that model (seat 0)
                    if let Some(m) = std::env::var("BOT_RIDE_MODEL").ok().and_then(|x| u64::from_str_radix(&x, 16).ok())
                        && let Some(car) = v.iter().find(|p| p.model == m)
                    {
                        let mut r = RIDE.lock().unwrap();
                        if r.0 == 0 {
                            *r = (car.id + 1, 0);
                        }
                    }
                    drivers.extend(v.iter().filter(|p| p.driver != NO_DRIVER).map(|p| p.id));
                    paints.extend(v.iter().filter(|p| p.colour[0] != 0).map(|p| (p.id, p.colour[0])));
                    if let Some(x) = v.first() {
                        veh_model = x.model;
                    }
                }
                Event::Closed(why) => {
                    log(&o.name, t0, &format!("closed: {why}"));
                    if (o.script == "rejoin" || o.script == "all") && !why.contains("full") {
                        std::thread::sleep(Duration::from_secs(3));
                        match connect(&o, t0) {
                            Some(n) => {
                                c = n;
                                joined_at = None;
                                continue;
                            }
                            None => return,
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        // a joiner's game drops what it heard nothing of for GONE_AFTER: the counts follow it
        for ch in presence.stale(now, altify_mp::mirror::GONE_AFTER) {
            if mirror_log {
                log(&o.name, t0, &format!("{} (silent for {} s)", show(ch, c.session().own().map(|s| s.pos)), altify_mp::mirror::GONE_AFTER.as_secs()));
            }
        }
        if now.duration_since(last_ents) >= Duration::from_secs(30) && (k <= 1) {
            last_ents = now;
            log(&o.name, t0, &format!("path {:?} rtt {:?} ms", c.paths(), c.rtts()));
            for (slot, r) in c.session().bandwidth() {
                log(&o.name, t0, &format!("bandwidth {}", r.line(*slot, c.paths().get(slot).copied().unwrap_or("connecting"))));
            }
            // what a joiner's game would spawn and delete for the mirror, a minute since joining
            let mins = joined_at.map_or(0.0, |at| now.duration_since(at).as_secs_f64() / 60.0).max(1.0 / 60.0);
            log(
                &o.name,
                t0,
                &format!(
                    "mirrored now {}, appeared {}, removed {}, churn {} (back within 10 s), replaced {}; spawns {:.1} and deletes {:.1} a minute",
                    presence.len(),
                    presence.added,
                    presence.removed,
                    presence.churn,
                    presence.replaced,
                    f64::from(presence.added) / mins,
                    f64::from(presence.removed) / mins
                ),
            );
            log(&o.name, t0, &format!("host world: {} ped ids, {} vehicle ids seen ({} with a driver, {} with a paint {:x?}), sample vehicle {veh_model:016x}", peds.len(), vehs.len(), drivers.len(), paints.len(), paints.values().take(3).collect::<Vec<_>>()));
        }
        let Some(at) = joined_at else {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        let alive = now.duration_since(at).as_secs_f32();
        // BOT_CAR=<model key>: asks the host for a shared car once, 5 s in
        if !car_asked
            && alive > 5.0
            && let (Some(m), Some(hp)) = (std::env::var("BOT_CAR").ok().and_then(|v| u64::from_str_radix(&v, 16).ok()), host_pos)
        {
            car_asked = true;
            c.request(altify_mp::proto::Request::SpawnCar { model: m, pos: [hp[0] + 6.0, hp[1], hp[2] + 0.5], heading: 90.0 });
            log(&o.name, t0, &format!("asked the host for a car {m:016x}"));
        }
        // a host whose first state came late (a crowded join over a bad link): around the host
        // after all, not around the default spot
        if centre_default && let Some(p) = host_pos {
            centre_default = false;
            centre = Some([p[0] + 3.0, p[1] + 3.0, p[2]]);
            person = None;
            log(&o.name, t0, "host state came late: moved to the host");
        }
        if centre.is_none() {
            centre_default = host_pos.is_none();
            // near the host, or (a host that waits for us, like the bot host) a default spot
            centre = host_pos.map(|p| [p[0] + 3.0, p[1] + 3.0, p[2]]).or_else(|| (alive > 2.0).then(|| std::env::var("BOT_AT").ok().and_then(|v| {
                let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                (n.len() == 3).then(|| [n[0], n[1], n[2]])
            }).unwrap_or([0.0, 0.0, 0.0])));
        }
        // movement, 20 times a second
        if now.duration_since(last_state) >= Duration::from_millis(50)
            && let Some(cn) = centre
        {
            last_state = now;
            let script = if o.script == "all" { ["circle", "run", "follow", "stand"][(alive as usize / 20) % 4] } else { o.script.as_str() };
            if script == "line" {
                // back and forth along a 30 m line through the centre; odd bots start at the other
                // end, so two bots pass each other every lap (visual tests)
                let lap = 30.0 / 1.5;
                let t = (alive + if k % 2 == 1 { lap } else { 0.0 }) % (2.0 * lap);
                let (x, dir) = if t < lap { (-15.0 + 1.5 * t, 1.0) } else { (15.0 - 1.5 * (t - lap), -1.0) };
                let lane = if k % 2 == 1 { 1.2 } else { -1.2 };
                let pos = [cn[0] + x, cn[1] + lane, cn[2]];
                let vel = [1.5 * dir, 0.0, 0.0];
                c.set_state(aimed(PlayerState { pos, heading: heading_of(vel), vel, mv: Move::Walk, air: false, anim: 0, health: 200, weapon: bot_weapon(), vehicle: 0, outfit: bot_outfit(), ride: bot_ride().0, seat: bot_ride().1, aim: 0, aim_at: [0.0; 3], shots: 0, t: clock() }));
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            if script == "person" {
                let p = person.get_or_insert_with(|| Person::new(cn, k));
                // BOT_DIE=1: dead for 5 s of every 30 s (death and respawn tests). The dead lie where
                // they fell: the walk stops, and goes on from there.
                let dead = std::env::var("BOT_DIE").is_ok() && (alive % 30.0) > 25.0;
                let (pos, vel, mv, heading, wave) = if dead { (p.pos, [0.0; 3], Move::Idle, p.heading, false) } else { p.step(cn, 0.05, now) };
                if wave && !emote.is_empty() {
                    let _ = c.set_anim(&emote);
                }
                c.set_state(aimed(PlayerState { pos, heading, vel, mv, air: false, anim: 0, health: if dead { 0 } else { 200 }, weapon: bot_weapon(), vehicle: o.drive, outfit: bot_outfit(), ride: bot_ride().0, seat: bot_ride().1, aim: 0, aim_at: [0.0; 3], shots: 0, t: clock() }));
                // BOT_HIT=<amount>: hits the host's player every 5 s (damage tests)
                if let Some(a) = std::env::var("BOT_HIT").ok().and_then(|v| v.parse::<u16>().ok())
                    && now.duration_since(last_hit) >= Duration::from_secs(5)
                {
                    last_hit = now;
                    c.report_hit(0, a, 0);
                    log(&o.name, t0, &format!("hit the host for {a}"));
                }
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let (pos, vel, mv) = match script {
                "run" | "circle" => {
                    let (r, w) = if script == "run" { (10.0, 0.5) } else { (4.0, 0.35) };
                    let a = alive * w + phase;
                    let pos = [cn[0] + r * a.cos(), cn[1] + r * a.sin(), cn[2]];
                    let vel = [-r * w * a.sin(), r * w * a.cos(), 0.0];
                    (pos, vel, Move::from_speed(r * w))
                }
                "drive" => {
                    // a winding loop at about 25 m/s: the radius swings between 52 and 68 m
                    let w = 0.4;
                    let a = alive * w + phase;
                    let r = 60.0 + 8.0 * (3.0 * a).sin();
                    let dr = 24.0 * (3.0 * a).cos() * w;
                    let pos = [cn[0] + r * a.cos(), cn[1] + r * a.sin(), cn[2]];
                    (pos, [dr * a.cos() - r * w * a.sin(), dr * a.sin() + r * w * a.cos(), 0.0], Move::InVehicle)
                }
                "follow" => {
                    let hp = host_pos.unwrap_or(cn);
                    let p = [hp[0] - 2.0 - k as f32, hp[1] - 2.0, hp[2]];
                    (p, [0.0; 3], Move::Idle)
                }
                _ => (cn, [0.0; 3], Move::Idle),
            };
            let heading = if mv == Move::Idle { 0.0 } else { heading_of(vel) };
            // BOT_DRIVE_CYCLE=N: drives for N s, then stands out of the car for N s, and so on
            let drive = match std::env::var("BOT_DRIVE_CYCLE").ok().and_then(|v| v.parse::<f32>().ok()) {
                Some(n) if n > 0.0 && since_start() % (2.0 * n) >= n => 0,
                _ => o.drive,
            };
            let mv = if drive != 0 { Move::InVehicle } else { mv };
            if let Some(name) = emote_due(&mut emote_n) {
                let _ = c.set_anim(&name);
                log(&o.name, t0, &format!("emote {name}"));
            }
            c.set_state(aimed(PlayerState { pos, heading, vel, mv, air: false, anim: 0, health: 200, weapon: bot_weapon(), vehicle: drive, outfit: bot_outfit(), ride: bot_ride().0, seat: bot_ride().1, aim: 0, aim_at: [0.0; 3], shots: 0, t: clock() }));
        }
        if matches!(o.script.as_str(), "chatty" | "all") && now.duration_since(last_chat) >= Duration::from_secs(15) {
            last_chat = now;
            let line = LINES[(alive as usize / 15 + k) % LINES.len()];
            let _ = c.chat(&format!("{line} ({})", o.name));
        }
        if o.script == "all" && now.duration_since(last_skin) >= Duration::from_secs(45) {
            last_skin = now;
            skin = (skin + 1) % SKINS.len();
            let _ = c.set_skin(SKINS[skin]);
            log(&o.name, t0, &format!("skin {}", SKINS[skin]));
        }
        if matches!(o.script.as_str(), "rejoin") && alive > 30.0 {
            log(&o.name, t0, "leaving to rejoin");
            c.leave();
            std::thread::sleep(Duration::from_secs(3));
            match connect(&o, t0) {
                Some(n) => {
                    c = n;
                    joined_at = None;
                }
                None => return,
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    log(&o.name, t0, &format!("done: {} states seen; mirrored appeared {}, removed {}, churn {} (back within 10 s); leaving", stats.0, presence.added, presence.removed, presence.churn));
    c.leave();
}

/// A fake world: the clock runs fast, the weather changes, a few peds walk around the first
/// joiner, two cars drive circles.
fn host(o: Opts, t0: Instant) {
    let end = t0 + Duration::from_secs(o.secs);
    let mut c = match Client::host(&o.pass, &o.name, "jason", &o.cfg, o.lan_port) {
        Ok(c) => c,
        Err(e) => return log(&o.name, t0, &format!("could not host: {e}")),
    };
    log(&o.name, t0, &format!("hosting on UDP {} (node {})", c.local_port(), c.node_id()));
    let weathers = ["am_clear", "am_clouds", "am_rain", "am_fog"].map(joaat);
    let mut origin: Option<[f32; 3]> = None;
    let (mut last_state, mut last_world, mut last_ents) = (Instant::now(), Instant::now(), Instant::now());
    let veh_model: u64 = std::env::var("BOT_VEHICLE").ok().and_then(|v| u64::from_str_radix(&v, 16).ok()).unwrap_or(0);
    while Instant::now() < end {
        let now = Instant::now();
        for e in c.poll(now) {
            match e {
                Event::State { state, .. } => {
                    if origin.is_none() {
                        log(&o.name, t0, &format!("first joiner at {:?}", state.pos));
                    }
                    origin.get_or_insert(state.pos);
                }
                Event::Joined(r) => log(&o.name, t0, &format!("{} joined ({})", r.name, r.model)),
                Event::Left { name, .. } => log(&o.name, t0, &format!("{name} left")),
                Event::Chat { name, text, .. } => {
                    log(&o.name, t0, &format!("chat {name}: {text}"));
                    let _ = c.chat(&format!("bot host heard: {text}"));
                }
                Event::Skin { slot, model } => log(&o.name, t0, &format!("#{slot} skin {model}")),
                Event::Closed(why) => return log(&o.name, t0, &format!("closed: {why}")),
                _ => {}
            }
        }
        let t = t0.elapsed().as_secs_f32();
        if let Some(org) = origin {
            if now.duration_since(last_state) >= Duration::from_millis(50) {
                last_state = now;
                let a = t * 0.3;
                let vel = [-1.5 * a.sin(), 1.5 * a.cos(), 0.0];
                c.set_state(aimed(PlayerState { pos: [org[0] + 5.0 * a.cos(), org[1] + 5.0 * a.sin(), org[2]], heading: heading_of(vel), vel, mv: Move::Walk, air: false, anim: 0, health: 200, weapon: bot_weapon(), vehicle: 0, outfit: bot_outfit(), ride: bot_ride().0, seat: bot_ride().1, aim: 0, aim_at: [0.0; 3], shots: 0, t: clock() }));
            }
            if now.duration_since(last_ents) >= Duration::from_millis(100) {
                last_ents = now;
                let peds: Vec<EntPed> = (0..4u16)
                    .map(|i| {
                        let a = t * 0.2 + f32::from(i) * 1.57;
                        let r = 8.0 + f32::from(i) * 2.0;
                        let vel = [-r * 0.2 * a.sin(), r * 0.2 * a.cos(), 0.0];
                        EntPed { id: i, model: SOLDIER, pos: [org[0] + r * a.cos(), org[1] + r * a.sin(), org[2]], heading: heading_of(vel), vel, mv: Move::Walk }
                    })
                    .collect();
                let vehs: Vec<EntVeh> = if veh_model == 0 {
                    Vec::new()
                } else {
                    (0..2u16)
                        .map(|i| {
                            let a = t * 0.15 + f32::from(i) * std::f32::consts::PI;
                            let vel = [-25.0 * 0.15 * a.sin(), 25.0 * 0.15 * a.cos(), 0.0];
                            let paint = std::env::var("BOT_PAINT").ok().and_then(|v| u32::from_str_radix(&v, 16).ok()).unwrap_or(0);
                            // the first two peds drive the two cars
                            EntVeh { id: i, model: veh_model, pos: [org[0] + 25.0 * a.cos(), org[1] + 25.0 * a.sin(), org[2]], heading: heading_of(vel), vel, driver: i, colour: [paint, 0], owner: None }
                        })
                        .collect()
                };
                c.send_entities(clock(), &peds, &vehs);
            }
        }
        if now.duration_since(last_world) >= Duration::from_secs(1) {
            last_world = now;
            if t as u64 % 10 == 0 {
                for (slot, r) in c.session().bandwidth() {
                    log(&o.name, t0, &format!("bandwidth {}", r.line(*slot, c.paths().get(slot).copied().unwrap_or("connecting"))));
                }
            }
            // a game hour every 30 s, the weather every 2 minutes
            let mins = (t * 2.0) as u32 + 12 * 60;
            c.send_world(((mins / 60) % 24) as u8, (mins % 60) as u8, 0, weathers[(t as usize / 120) % weathers.len()]);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    log(&o.name, t0, "done, closing the world");
    c.leave();
}

/// The bot's clock for the samples it sends (ms since it started).
fn clock() -> u32 {
    (since_start() * 1000.0) as u32
}

/// BOT_OUTFIT=<outfit hash in hex>: the outfit the bot says it wears (outfit sync tests).
fn bot_outfit() -> u32 {
    std::env::var("BOT_OUTFIT").ok().and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0)
}

/// The streamed car the bot rides (id + 1, seat), from BOT_RIDE_MODEL.
static RIDE: std::sync::Mutex<(u16, i8)> = std::sync::Mutex::new((0, -1));

thread_local! {
    /// The bot's number in its swarm (its seat in a shared car: 0, 1, 2, ...).
    static BOT_K: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Seconds since the bot program started.
fn since_start() -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// BOT_AIM=dx,dy,dz: the bot aims at that point next to it (aiming tests); BOT_FIRE=1 fires for
/// 1.5 s of every 4 s while aiming.
fn aimed(s: PlayerState) -> PlayerState {
    aim_of(fly(s))
}

/// BOT_FLY=height,period: the bot leaves the ground for the second half of every period (s), up
/// to that height (m) and down again, and says it is in the air meanwhile (height blend tests).
fn fly(mut s: PlayerState) -> PlayerState {
    let Some(d) = std::env::var("BOT_FLY").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|d| d.len() == 2 && d[1] > 0.5) else { return s };
    let phase = since_start() % d[1] / d[1];
    if phase >= 0.5 {
        let a = (phase - 0.5) * 2.0 * std::f32::consts::PI;
        s.pos[2] += d[0] * a.sin();
        s.vel[2] = d[0] * a.cos() * 2.0 * std::f32::consts::PI / d[1];
        s.air = true;
    }
    s
}

fn aim_of(mut s: PlayerState) -> PlayerState {
    let Some(d) = std::env::var("BOT_AIM").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|d| d.len() == 3) else { return s };
    let firing = std::env::var("BOT_FIRE").is_ok() && since_start() % 4.0 < 1.5;
    s.aim = if firing { 2 } else { 1 };
    // 6 shots a second while firing, counted over the whole run
    if std::env::var("BOT_FIRE").is_ok() {
        let t = since_start();
        s.shots = ((((t / 4.0).floor() * 1.5 + (t % 4.0).min(1.5)) * 6.0) as u32 & 0xff) as u8;
    }
    s.aim_at = [s.pos[0] + d[0], s.pos[1] + d[1], s.pos[2] + d[2]];
    s
}

/// BOT_EMOTES=a,b,c: the actions the bot plays in turn, one every BOT_EMOTE_EVERY s (default 12).
fn emote_due(last: &mut Option<usize>) -> Option<String> {
    let list: Vec<String> = std::env::var("BOT_EMOTES").ok()?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let every = std::env::var("BOT_EMOTE_EVERY").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(12.0).max(1.0);
    let n = (since_start() / every) as usize;
    if list.is_empty() || *last == Some(n) {
        return None;
    }
    *last = Some(n);
    Some(list[n % list.len()].clone())
}

/// BOT_RIDE=<stream id>,<seat>: the bot says it sits in that streamed car (riding tests).
/// BOT_RIDE_CYCLE=N: it rides for N s, then stands out of the car for N s, and so on.
fn bot_ride() -> (u16, i8) {
    if let Some(n) = std::env::var("BOT_RIDE_CYCLE").ok().and_then(|v| v.parse::<f32>().ok())
        && n > 0.0
        && since_start() % (2.0 * n) >= n
    {
        return (0, -1);
    }
    let r = *RIDE.lock().unwrap();
    if r.0 != 0 {
        // a seat each: bot 1 seat 0 (front passenger), bot 2 seat 1, ...
        return (r.0, (BOT_K.with(|k| k.get()).max(1) as i8 - 1) % 7);
    }
    std::env::var("BOT_RIDE").ok().and_then(|v| {
        let (a, b) = v.split_once(',')?;
        Some((a.trim().parse::<u16>().ok()? + 1, b.trim().parse::<i8>().ok()?))
    }).unwrap_or((0, -1))
}

/// BOT_WEAPON=<weapon name or hash in hex>: the weapon the bot says it holds (weapon tests).
fn bot_weapon() -> u32 {
    std::env::var("BOT_WEAPON").ok().map_or(0, |v| u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or_else(|_| joaat(&v)))
}
