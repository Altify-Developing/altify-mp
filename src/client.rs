//! One player in one world: the pass keys, the transport (net.rs), the LAN responder or probe
//! (lan.rs) and the session (session.rs), driven by `poll` from one thread.
//!
//! Join order: a typed `ip:port` first; else the LAN / VPN probe (about 2 s); then iroh's own
//! lookups (n0 DNS / pkarr, mainline DHT, mDNS), direct by hole punching, relay as the fallback.

use crate::crypto::Keys;
use crate::lan;
use crate::net::{Link, NetConfig};
use crate::proto::{EntPed, EntVeh, PlayerState, Request, Roster};
use crate::session::{Event, Role, Session};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

pub struct Client {
    sess: Session,
    link: Option<Link>,
    _lan: Option<lan::Responder>,
    /// How the joiner found the host, for /players.
    pub found_by: &'static str,
}

/// `ip`, `ip:port` (port defaults to the host port).
pub fn parse_addr(s: &str) -> Result<SocketAddr, String> {
    if let Ok(a) = s.parse::<SocketAddr>() {
        return Ok(a);
    }
    s.parse::<Ipv4Addr>().map(|ip| SocketAddr::from((ip, crate::net::DEFAULT_PORT))).map_err(|_| format!("{s} is not an IPv4 address or ip:port"))
}

impl Client {
    pub fn host(pass: &str, name: &str, model: &str, cfg: &NetConfig, lan_port: u16) -> Result<Client, String> {
        let keys = Keys::derive(pass)?;
        let link = Link::host(&keys, cfg)?;
        let mut sess = Session::new(keys.clone(), Role::Host, name, model, Instant::now());
        sess.mirror = cfg.mirror;
        let lan = cfg.lan.then(|| lan::Responder::start(keys, lan_port, link.local_port, sess.instance(), cfg.loopback).ok()).flatten();
        Ok(Client { sess, link: Some(link), _lan: lan, found_by: "host" })
    }

    pub fn join(pass: &str, name: &str, model: &str, cfg: &NetConfig, lan_port: u16, manual: Option<SocketAddr>) -> Result<Client, String> {
        let keys = Keys::derive(pass)?;
        let mut cfg = cfg.clone();
        if manual.is_some() && cfg.relay_only {
            return Err("relay_only=1 never connects directly: join without the address, or set relay_only=0".into());
        }
        let found_by = if let Some(a) = manual {
            cfg.direct.insert(0, a);
            "typed address"
        } else if let Some(a) = match cfg.lan.then(|| lan::find(&keys, lan_port, &[Ipv4Addr::LOCALHOST], Duration::from_secs(2), cfg.loopback)) {
            Some(lan::Found::One(a)) => Some(a),
            Some(lan::Found::Several(v)) => {
                let list = v.iter().map(|a| a.ip().to_string()).collect::<Vec<_>>().join(", ");
                return Err(format!("{} parties on your network use this pass ({list}): /join <pass> <ip> picks one. A longer, unusual pass avoids this", v.len()));
            }
            _ => None,
        } {
            cfg.direct.insert(0, SocketAddr::V4(a));
            "LAN / VPN"
        } else if cfg.lan_only() && cfg.direct.is_empty() {
            return Err("no host with that pass on this network (LAN / VPN only mode: no relay and no lookups configured)".into());
        } else {
            "internet lookup"
        };
        let link = Link::join(&keys, &cfg)?;
        let sess = Session::new(keys, Role::Joiner, name, model, Instant::now());
        Ok(Client { sess, link: Some(link), _lan: None, found_by })
    }

    pub fn session(&self) -> &Session {
        &self.sess
    }

    /// Moves frames both ways and runs the timers; what happened comes back.
    pub fn poll(&mut self, now: Instant) -> Vec<Event> {
        if let Some(l) = &self.link {
            self.sess.set_links_at(l.links(), now);
            for f in l.poll() {
                self.sess.on_frame(&f, now);
            }
        }
        self.sess.tick(now);
        self.flush();
        if let Some(l) = &self.link {
            for slot in self.sess.take_gone() {
                l.drop_slot(slot);
            }
        }
        self.sess.take_events()
    }

    fn flush(&mut self) {
        if let Some(l) = &self.link {
            for (reliable, f) in self.sess.take_out() {
                l.send(reliable, f);
            }
        }
    }

    pub fn set_state(&mut self, s: PlayerState) {
        self.sess.set_state(s);
        self.flush();
    }
    pub fn chat(&mut self, text: &str) -> Result<(), String> {
        let r = self.sess.chat(text);
        self.flush();
        r
    }
    /// A dev link text (see `Session::dev`).
    pub fn dev(&mut self, to: u8, kind: crate::proto::DevKind, id: u16, part: u8, parts: u8, text: &str) -> Result<(), String> {
        let r = self.sess.dev(to, kind, id, part, parts, text);
        self.flush();
        r
    }
    pub fn set_skin(&mut self, model: &str) -> Result<(), String> {
        let r = self.sess.set_skin(model);
        self.flush();
        r
    }
    pub fn set_anim(&mut self, name: &str) -> Result<(), String> {
        let r = self.sess.set_anim(name);
        self.flush();
        r
    }
    pub fn send_world(&mut self, h: u8, m: u8, s: u8, weather: u32) {
        self.sess.send_world(h, m, s, weather);
        self.flush();
    }
    pub fn send_entities(&mut self, t: u32, peds: &[EntPed], vehs: &[EntVeh]) {
        self.sess.send_entities(t, peds, vehs);
        self.flush();
    }
    pub fn kick(&mut self, name: &str) -> Result<String, String> {
        let slot = self.sess.slot_of(name).ok_or_else(|| format!("no player called {name}"))?;
        if !self.sess.kick(slot) {
            return Err("only the host can kick".into());
        }
        self.flush();
        if let Some(l) = &self.link {
            l.drop_slot(slot);
        }
        Ok(format!("{name} was removed from the party"))
    }
    pub fn set_look(&mut self, look: &str) {
        self.sess.set_look(look);
        self.flush();
    }
    pub fn report_hit(&mut self, target: u8, amount: u16, weapon: u32) {
        self.sess.report_hit(target, amount, weapon);
        self.flush();
    }
    pub fn request(&mut self, r: Request) {
        self.sess.request(r);
        self.flush();
    }
    pub fn shared_car_gone(&mut self, slot: u8, id: u16) {
        self.sess.shared_car_gone(slot, id);
        self.flush();
    }
    pub fn roster(&self) -> Vec<Roster> {
        self.sess.roster()
    }
    /// Per slot: "direct", "relay" or "connecting" (the joiner sees only the host, slot 0).
    pub fn paths(&self) -> BTreeMap<u8, &'static str> {
        self.link.as_ref().map(Link::paths).unwrap_or_default()
    }
    /// Per peer: relayed or not, round trip, packets lost lately.
    pub fn links(&self) -> BTreeMap<u8, crate::mirror::LinkInfo> {
        self.link.as_ref().map(Link::links).unwrap_or_default()
    }
    /// Round trip time per peer (ms).
    pub fn rtts(&self) -> BTreeMap<u8, u32> {
        self.link.as_ref().map(Link::rtts).unwrap_or_default()
    }
    pub fn node_id(&self) -> String {
        self.link.as_ref().map(Link::node_id).unwrap_or_default()
    }
    /// The simulated network's counts, when one is on (tests).
    pub fn sim_stats(&self) -> Option<[u32; 4]> {
        self.link.as_ref().and_then(Link::sim_stats)
    }
    pub fn local_port(&self) -> u16 {
        self.link.as_ref().map_or(0, |l| l.local_port)
    }

    /// Says goodbye and shuts the network down (blocks up to about 3 s: not on the game threads).
    pub fn leave(&mut self) {
        self.sess.leave();
        self.flush();
        if let Some(l) = self.link.take() {
            std::thread::sleep(Duration::from_millis(100));
            l.close();
        }
    }
}

impl Client {
    /// Gone without a goodbye, as when the game crashes or the cable is pulled (tests).
    pub fn abandon(mut self) {
        drop(self.link.take());
        self._lan = None;
    }

    /// A raw frame for the host, as a changed or broken client might send (tests).
    pub fn send_raw(&self, reliable: bool, payload: &[u8]) {
        if let Some(l) = &self.link {
            let mut f = vec![0u8];
            f.extend_from_slice(payload);
            l.send(reliable, f);
        }
    }

    /// This client plays a player whose build has another protocol number (tests). Before the
    /// first `poll`.
    pub fn pretend_version(&mut self, v: u8) {
        self.sess.pretend_version(v);
    }

    /// Frames the session refused (not ours, replayed, malformed).
    pub fn refused(&self) -> u32 {
        self.sess.refused
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.link.is_some() {
            self.leave();
        }
    }
}
