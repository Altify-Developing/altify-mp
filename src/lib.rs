// Altify MP, a worldsmith-expanded plugin (GPL-3.0-or-later). Uses the worldsmith plugin API
// (ws_api.rs, copied from "worldsmith by worldsmithh": see the README's credits).

//! Multiplayer sync: each player runs their own world, the host's world is the reference.
//! `/host <pass>` and `/join <pass>` are all a player needs (see README.md, NETWORKING.md).

#![allow(clippy::missing_safety_doc)]

pub mod carpool;
pub mod client;
pub mod crypto;
pub mod devlink;
pub mod game;
pub mod interp;
pub mod lan;
pub mod mirror;
pub mod net;
pub mod overlay;
pub mod proto;
pub mod session;
pub mod workshop;
pub mod world;
pub mod ws_api;

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;
use ws_api::*;

/// The model remote players get until they pick a skin.
pub const DEFAULT_MODEL: &str = "jason";

macro_rules! log {
    ($($t:tt)*) => {
        if let Some(h) = $crate::ws_api::host() {
            h.log(&format!($($t)*));
        }
    };
}

/// Panics must not unwind into the host (extern "C").
pub(crate) fn guard<R: Default>(what: &'static str, f: impl FnOnce() -> R) -> R {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|e| {
        let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        log!("error: {what} panicked (caught): {msg}");
        R::default()
    })
}

/// What Menu > Plugins and the log show: the release version and the wire protocol. Players of one
/// party need the same protocol (`proto::VERSION`; a test keeps the two in step).
macro_rules! version_text {
    () => {
        concat!(env!("CARGO_PKG_VERSION"), " (protocol 7)")
    };
}
const VERSION_TEXT: &str = version_text!();

struct Info(PluginInfo);
unsafe impl Sync for Info {}

static INFO: Info = Info(PluginInfo {
    abi_version: ABI_VERSION,
    size: std::mem::size_of::<PluginInfo>() as u32,
    name: cstr!("Altify MP"),
    version: cstr!(version_text!()),
    description: cstr!("Multiplayer: /host [pass], /join <pass> [ip[:port]], /leave, /players, /say, /skin, /anim, /mpname"),
    shutdown: Some(shutdown),
    unloading: Some(unloading),
});

static WORKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
/// `/tp` looks for a spot beside the player only this close (m): further, the ground there is not
/// loaded in our game yet.
const TP_PROBE_NEAR: f32 = 300.0;
/// The chat-mode key (default Y), 0 for none.
static CHAT_KEY: AtomicU32 = AtomicU32::new(0x59);
static SHIFT: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn on_tick(_: *mut c_void) {
    if let Some(h) = host() {
        guard("mp tick", || game::tick(h));
    }
}

unsafe extern "C" fn on_draw(_: *mut c_void, frame: *mut Frame) -> i32 {
    guard("mp draw", || {
        let Some(f) = (unsafe { frame.as_mut() }) else { return 0 };
        i32::from(overlay::draw(f))
    })
}

unsafe extern "C" fn on_key(_: *mut c_void, vk: u32, down: i32, _alt: i32) -> i32 {
    i32::from(guard("mp key", || key(vk as u16, down != 0)))
}

/// Chat mode: the chat key opens a line on the overlay; Enter sends it, Esc drops it.
fn key(vk: u16, down: bool) -> bool {
    const SHIFTS: [u16; 3] = [0x10, 0xa0, 0xa1];
    if SHIFTS.contains(&vk) {
        SHIFT.store(down, Ordering::Relaxed);
        return false;
    }
    let Some(h) = host() else { return false };
    let typing = game::with(|s| s.typing.is_some());
    if !typing {
        let ui = h.ui_state();
        let free = ui & (UI_MENU_OPEN | UI_CHAT_TYPING | UI_OTHER_OVERLAY) == 0 && ui & UI_GAME_FOCUSED != 0;
        let connected = game::with(|s| s.role.is_some());
        // First Esc (or P) opens the host's pause screen; the next one closes it and snaps the
        // remotes. Never taken from the game, and not while the trainer menu or another overlay
        // has the keys (their Esc closes them, not the pause menu).
        if matches!(vk, 0x1b | 0x50) && ui & (UI_MENU_OPEN | UI_OTHER_OVERLAY) == 0 {
            game::with(|s| game::host_pause_key(s, down));
        }
        if down && connected && free && u32::from(vk) == CHAT_KEY.load(Ordering::Relaxed) {
            game::with(|s| s.typing = Some(String::new()));
            h.request_redraw();
            return true;
        }
        return false;
    }
    if !down {
        return true;
    }
    let line = game::with(|s| {
        let t = s.typing.as_mut()?;
        match vk {
            0x0d => return s.typing.take().filter(|l| !l.trim().is_empty()),
            0x1b => s.typing = None,
            0x08 => {
                t.pop();
            }
            _ => {
                if let Some(c) = char_of(vk, SHIFT.load(Ordering::Relaxed))
                    && t.len() < proto::MAX_CHAT
                {
                    t.push(c);
                }
            }
        }
        None
    });
    if let Some(l) = line {
        game::queue(game::Cmd::Say(l));
    }
    h.request_redraw();
    true
}

fn split(line: &str) -> (String, &str) {
    let line = line.trim().trim_start_matches('/');
    match line.split_once(char::is_whitespace) {
        Some((v, r)) => (v.to_ascii_lowercase(), r.trim()),
        None => (line.to_ascii_lowercase(), ""),
    }
}

/// The action an `/e`, `/emote` or `/act` line sends to the others. `list` asks for the trainer's
/// list; stop, c and cancel clear the action. No world or no name sends nothing.
fn action_for_others(active: bool, rest: &str) -> Option<String> {
    if !active {
        return None;
    }
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    if first == "list" {
        return None;
    }
    if matches!(first, "stop" | "c" | "cancel") {
        return Some(String::new());
    }
    // /act <action> all plays on everyone nearby in the trainer; the remote puppet gets the action
    let name = match (words.next(), words.next()) {
        (None, _) => first,
        (Some("all"), None) => first,
        _ => return None,
    };
    (proto::anim_ok(name) && name.len() <= proto::MAX_ANIM).then(|| name.to_string())
}

/// A verb line: the reply.
pub fn verb(line: &str) -> Option<String> {
    let (verb, rest) = split(line);
    let h = host();
    Some(match verb.as_str() {
        "host" | "join" if game::with(|s| s.role.is_some()) => {
            let what = game::with(|s| if s.role == Some(session::Role::Host) { "you are hosting a world" } else { "you are in a world" });
            format!("{what}: /leave first, then /{verb} again")
        }
        // no pass: a strong one is made, said here only (never logged)
        "host" if rest.is_empty() => {
            let pass = crypto::make_pass();
            game::queue(game::Cmd::Host(pass.clone()));
            format!("opening your world with the pass {pass}\nfriends type: /join {pass}")
        }
        "host" => {
            if let Err(e) = crypto::check_pass(rest) {
                return Some(format!("/host <pass>: {e}"));
            }
            game::queue(game::Cmd::Host(rest.to_string()));
            match crypto::weak_pass_note(rest) {
                Some(n) => format!("opening your world... (note: {n})"),
                None => "opening your world...".into(),
            }
        }
        "join" => {
            // the pass may have spaces; a last word that reads as an address is the address
            let (pass, addr) = match rest.rsplit_once(char::is_whitespace) {
                Some((p, a)) if client::parse_addr(a).is_ok() && crypto::check_pass(p.trim()).is_ok() => (p.trim(), client::parse_addr(a).ok()),
                _ => (rest, None),
            };
            if let Err(e) = crypto::check_pass(pass) {
                return Some(format!("/join <pass> [ip[:port]]: {e}"));
            }
            // the official mod check first, unless mod_check=0 (see workshop.rs)
            if h.is_some_and(|h| h.setting("mod_check").is_none_or(|v| v.trim() != "0"))
                && let Some(r) = workshop::on_join(pass, addr, ws_say, ws_join)
            {
                return Some(r);
            }
            game::queue(game::Cmd::Join(pass.to_string(), addr));
            "joining...".into()
        }
        "leave" => {
            // the worker says what happened (left, closed your world, not in one)
            game::queue(game::Cmd::Leave);
            String::new()
        }
        "players" => game::players_text(),
        "mpdebug" => game::debug_text(),
        "mpdev" => game::dev_verb(rest),
        "mpdiag" => game::diag_verb(),
        "mphurt" if !rest.is_empty() => game::hurt_verb(rest),
        "mpboom" if !rest.is_empty() => game::boom_verb(rest),
        "mpcar" => {
            let model = if rest.is_empty() { None } else { match u64::from_str_radix(rest.trim().trim_start_matches("0x"), 16) {
                Ok(k) if k != 0 => Some(k),
                _ => return Some("mpcar [model key in hex]: a car for everyone (or the one you are in)".into()),
            } };
            game::queue(game::Cmd::Car(model));
            String::new()
        }
        "mpcam" if !rest.is_empty() => game::cam_verb(rest),
        "mpshot" if !rest.is_empty() => {
            let w: Vec<&str> = rest.split_whitespace().collect();
            let size = match w.as_slice() {
                [_, .., a, b] => a.parse().ok().zip(b.parse().ok()),
                _ => None,
            };
            let path = if size.is_some() { w[..w.len() - 2].join(" ") } else { rest.to_string() };
            overlay::save_bmp(&path, size).unwrap_or_else(|e| e)
        }
        "say" if !rest.is_empty() => {
            game::queue(game::Cmd::Say(rest.to_string()));
            String::new()
        }
        "skin" if !rest.is_empty() => {
            game::queue(game::Cmd::Skin(rest.to_string()));
            format!("skin: {rest}")
        }
        "anim" => {
            game::queue(game::Cmd::Anim(if rest == "stop" { String::new() } else { rest.to_string() }));
            String::new()
        }
        "kick" if !rest.is_empty() => {
            game::queue(game::Cmd::Kick(rest.to_string()));
            String::new()
        }
        // /e and /act: noted for the others, then left to the trainer to play here
        "e" | "emote" | "act" => {
            if let Some(name) = action_for_others(game::with(|s| s.role.is_some()), rest) {
                game::queue(game::Cmd::Emote(name));
            }
            return None;
        }
        // /tp (nearest player) or /tp <name>; /tp x y z stays the trainer's own
        "tp" | "teleport" => {
            let first = rest.split_whitespace().next().unwrap_or("");
            if first.parse::<f32>().is_ok() {
                return None;
            }
            let (text, at, away) = game::tp_verb(rest)?;
            if at.iter().all(|c| c.is_finite())
                && let Some(h) = h
            {
                // beside them on their own level (a roof over the spot is not their level); far
                // away our game has no ground loaded there, so the probes would only cost time
                let at = if away <= TP_PROBE_NEAR { game::tp_stand(at, |x, y, z| h.ground_z(x, y, z)) } else { [at[0], at[1], at[2] + 0.5] };
                h.teleport_async(at, true, None, std::ptr::null_mut());
            }
            text
        }
        "mpname" | "name" if !rest.is_empty() => {
            let n = session::clean_name(rest);
            h?.set_setting("name", &n);
            format!("your name in worlds you join from now: {n}")
        }
        _ => return None,
    })
}

fn ws_say(text: &str) {
    if let Some(h) = host() {
        h.say(&format!("[MP] {text}"));
        h.log(&format!("chat: {text}"));
    }
}

fn ws_join(pass: String, addr: Option<std::net::SocketAddr>) {
    game::queue(game::Cmd::Join(pass, addr));
}

unsafe extern "C" fn on_verb(_: *mut c_void, line: Str, sink: Sink, ctx: *mut c_void) -> i32 {
    let line = unsafe { line.to_string_lossy() };
    guard("mp verb", || match verb(&line) {
        Some(r) => {
            reply(sink, ctx, &r);
            1
        }
        None => 0,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn worldsmith_plugin_init(api: *const Api) -> *const PluginInfo {
    if !install(api) {
        return std::ptr::null();
    }
    let Some(h) = host() else { return std::ptr::null() };
    game::STOP.store(false, Ordering::SeqCst);
    game::DEVLINK.store(h.setting("devlink").is_none_or(|v| v.trim() != "0"), Ordering::Relaxed);
    game::HOST_PAUSE.store(game::host_pause_setting(h.setting("host_pause").as_deref()), Ordering::Relaxed);
    if let Some(k) = h.setting("chat_key").and_then(|k| u32::from_str_radix(k.trim().trim_start_matches("0x"), 16).ok()) {
        CHAT_KEY.store(k, Ordering::Relaxed);
    }
    h.on_tick(on_tick, std::ptr::null_mut());
    h.on_overlay(on_draw, std::ptr::null_mut());
    h.on_key(on_key, std::ptr::null_mut());
    for (v, help) in [
        ("host", "[pass]: open your world to friends with the pass (none: a strong one is made)"),
        ("join", "<pass> [ip[:port]]: join the world with that pass"),
        ("leave", "leave the world"),
        ("players", "who is in the world, direct or relay"),
        ("say", "<text>: chat to the world"),
        ("skin", "<model>: your model, as the others see it"),
        ("anim", "<action> | stop: play an action the others see"),
        ("mpname", "<name>: your name in worlds"),
        ("name", "<name>: your name in worlds (saved)"),
        ("kick", "<name>: remove a player from your world (host)"),
        ("tp", "[name]: to the nearest player, or the one named (x y z: the trainer's own)"),
        ("teleport", ""),
        ("e", ""),
        ("emote", ""),
        ("act", "the action also plays on the other players' puppets"),
        ("mpcar", "[model key]: a car for everyone, from the host's world"),
        ("mpdebug", "puppets and placement, for testing"),
        ("mpdev", "<text>: a note for every player's dev link log (devlink=0 turns it off)"),
        ("mpdiag", "ask every player for a diagnostic snapshot, saved to the dev link log"),
        ("mphurt", "<slot> <amount>: damage a puppet, for testing"),
        ("mpboom", "<slot>: blow up a player's car puppet (0: yours), for testing"),
        ("mpcam", "<slot> [angle dist height] | off: a camera on a player, for testing"),
        ("mpshot", "<file.bmp>: the HUD as a picture, for screenshots"),
    ] {
        // e / emote / act only watch: the trainer's own command must still run (chat only, no help line of ours)
        let flags = if matches!(v, "e" | "emote" | "act") { VERB_CHAT } else { VERB_CHAT | VERB_DEVCMD };
        h.add_verb(v, flags, help, on_verb, std::ptr::null_mut());
    }
    *WORKER.lock().unwrap_or_else(|p| p.into_inner()) = Some(std::thread::spawn(|| {
        let mut w = game::Worker::new();
        while !game::STOP.load(Ordering::SeqCst) {
            if let Some(h) = host() {
                guard("mp worker", || w.step(h));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // leave the world before the code goes away
        if let Some(h) = host() {
            guard("mp leave", || {
                game::queue(game::Cmd::Leave);
                w.step(h);
            });
        }
    }));
    log!("Altify MP {VERSION_TEXT} on worldsmith {}", h.host_version());
    &INFO.0
}

/// Unload, the script thread still running: delete every puppet.
unsafe extern "C" fn unloading() {
    if let Some(h) = host() {
        guard("mp unloading", || game::unloading(h));
    }
}

/// Unload: no callback runs any more. Leave the world and stop the network threads.
unsafe extern "C" fn shutdown() {
    game::STOP.store(true, Ordering::SeqCst);
    if let Some(t) = WORKER.lock().unwrap_or_else(|p| p.into_inner()).take() {
        let _ = t.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_null_host_and_matches_the_abi() {
        assert!(unsafe { worldsmith_plugin_init(std::ptr::null()) }.is_null());
        assert_eq!(INFO.0.abi_version, ABI_VERSION);
        assert_eq!(ABI_VERSION, 1 << 16 | 9, "needs the 1.9 host API (shooting)");
    }

    #[test]
    fn the_shown_version_names_the_wire_protocol() {
        assert_eq!(VERSION_TEXT, format!("{} (protocol {})", env!("CARGO_PKG_VERSION"), proto::VERSION));
    }

    #[test]
    fn action_lines_are_named_for_the_others() {
        assert_eq!(action_for_others(true, "wave"), Some("wave".into()));
        assert_eq!(action_for_others(true, "wave all"), Some("wave".into()));
        assert_eq!(action_for_others(true, "twerk:2"), Some("twerk:2".into()));
        assert_eq!(action_for_others(true, "stop"), Some(String::new()));
        assert_eq!(action_for_others(true, "list"), None);
        assert_eq!(action_for_others(true, "wave extra"), None);
        assert_eq!(action_for_others(true, "a name"), None);
        assert_eq!(action_for_others(false, "wave"), None);
        assert_eq!(action_for_others(true, ""), None);
    }

    #[test]
    fn verbs_check_their_arguments() {
        assert!(verb("/host short").unwrap().contains("at least 8"));
        assert!(verb("/host 12345678").unwrap().contains("too common"));
        assert!(verb("/join password123").unwrap().contains("too common"));
        assert!(verb("join").unwrap().contains("at least 8"));
        assert_eq!(verb("/nothing here"), None);
        assert!(verb("/players").unwrap().contains("not in a world"));
        game::CMDS.lock().unwrap().clear();
        verb("/join my long pass 10.0.0.5:27015");
        verb("/join my long pass");
        verb("/host my long pass");
        assert_eq!(
            *game::CMDS.lock().unwrap(),
            [game::Cmd::Join("my long pass".into(), Some("10.0.0.5:27015".parse().unwrap())), game::Cmd::Join("my long pass".into(), None), game::Cmd::Host("my long pass".into())]
        );
        game::CMDS.lock().unwrap().clear();
        // /host alone: a made pass, told to the player and queued
        let r = verb("/host").unwrap();
        let made = match game::CMDS.lock().unwrap().as_slice() {
            [game::Cmd::Host(p)] => p.clone(),
            other => panic!("{other:?}"),
        };
        assert!(r.contains(&format!("/join {made}")) && crypto::check_pass(&made).is_ok(), "{r}");
        game::CMDS.lock().unwrap().clear();
    }
}
