//! The game side: our own state, the puppets for remote players and the mirrored world, and what
//! the overlay shows. Three threads touch it:
//! - the script thread (`tick`): natives only, never blocks;
//! - the plugin worker (`worker`): the network, and the host calls that block (spawn, delete,
//!   actions, Play-as);
//! - the overlay thread (`draw`): reads a snapshot.

use crate::client::Client;
use crate::interp::{Pose, Smooth, Track};
use crate::net::NetConfig;
use crate::proto::{EntPed, EntVeh, MAX_PEDS, MAX_VEHS, Move, NO_DRIVER, PlayerState};
use crate::session::{Event, Role};
use crate::world::{Candidate, RADIUS, Selector};
use crate::ws_api::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// natives (ids from the worldsmith host)
const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
const GET_ENTITY_COORDS: u64 = 0x6C66_0BB2_5792_A0F9;
const GET_ENTITY_HEADING: u64 = 0x91D0_AAF8_3DCF_226A;
const GET_ENTITY_VELOCITY: u64 = 0x2730_6B56_B7FA_2D4E;
const GET_ENTITY_HEALTH: u64 = 0x158C_3F08_7DC9_7878;
const GET_PED_MAX_HEALTH: u64 = 0x17CD_B10C_B8FF_5BE9;
const GET_ENTITY_MODEL: u64 = 0x6DEF_2C9A_2589_560C;
const GET_SELECTED_PED_WEAPON: u64 = 0xA8FE_D254_7BDA_3A0F;
const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
const GET_EQUIPPED_OUTFIT_FOR_PED: u64 = 0xC876_0534_6745_7493;
const GET_SCREEN_COORD_FROM_WORLD_COORD: u64 = 0x3374_F139_34AF_2850;
const IS_ENTITY_VISIBLE: u64 = 0x805B_FB35_0036_9134;
const SET_ENTITY_VISIBLE: u64 = 0x37B2_7ED0_E86B_4B03;
const BLIP_ADD_FOR_ENTITY: u64 = 0x2591_839E_DC08_B3D0;
const REMOVE_BLIP: u64 = 0xB855_5AB5_0D3C_3625;
const GET_BLIP_COORDS: u64 = 0x6842_59FC_DFE3_CE68;
const DOES_BLIP_EXIST: u64 = 0xBF7F_4C4E_327D_05E8;
const SET_BLIP_SPRITE: u64 = 0xF812_ADA3_8B08_B2CD;
const SET_BLIP_SCALE: u64 = 0x84D0_5DA8_2C78_BBE9;
/// (blip, modifier key): the colour keys below are blip modifiers (seen in game: red, yellow,
/// pink and teal dots); the unnamed override native 0xB8122E322D15FD34 hid the dot instead.
const BLIP_ADD_MODIFIER: u64 = 0x40E9_21D0_99D2_C9B5;
const BLIP_ANCHOR: u64 = 0xEA2B_E367;
/// The game's friendly style: it shows on the radar and the pause map (not the compass).
const BLIP_STYLE_FRIENDLY: u64 = 0xFAAB_68A9;
const BLIP_NPC: u64 = 0xD13F_4C9C;
const BLIP_CAR: u64 = 0x6825_49AA;
const BLIP_PLAYER_DOWNED: u64 = 0x94A2_E8BA;
/// The marker is easier to see than the style's default 0.7, without covering the map.
const PLAYER_BLIP_SCALE: f32 = 0.8;
/// GTA VI blip colour modifier keys, measured in the game, in the name-tag order: cyan, yellow,
/// green, red, purple, teal, amber and pink. These are not COLOR_* name hashes.
const PLAYER_BLIP_COLOURS: [u64; 8] = [
    0x33B8_815A, // cyan
    0x3223_79F4, // yellow
    0xA232_9CFC, // green
    0xF85D_CD5A, // red
    0xFC1D_56E5, // purple (blue tint)
    0x2E49_F70C, // teal
    0x3A1F_13CD, // amber
    0xA146_C369, // pink
];
const PLAYER_BLIP_CHECK_EVERY: Duration = Duration::from_millis(250);
/// A host with friends in keeps its game running through script pauses. The game's own pause menu
/// stops every script (our tick too), so these cannot reach it: seen in game.
const SET_GAME_PAUSED: u64 = 0xD74E_21B5_0513_F772;
const SET_THIS_SCRIPT_CAN_BE_PAUSED: u64 = 0x8609_15E7_CDEA_C891;
const GET_CLOCK_HOURS: u64 = 0x3D4E_6E66_37D3_0DF7;
const GET_CLOCK_MINUTES: u64 = 0x47DC_2440_B1E9_DDCE;
const SET_CLOCK_TIME: u64 = 0x04D2_1127_C5AD_3A60;
const GET_PREV_WEATHER_TYPE_HASH: u64 = 0x09D5_557C_AEFD_E2C9;
const SET_WEATHER_TYPE: u64 = 0x01F6_A4A5_A6E8_B0E5;
const SET_WEATHER_TYPE_FROZEN: u64 = 0x247E_EB50_28B5_3208;
const PED_DENSITY: [u64; 3] = [0x20E1_0293_D13A_DD21, 0x1DF5_91DA_54F2_AAC0, 0x5E3F_C767_85AA_9EBC];
const TRAFFIC_DENSITY: [u64; 3] = [0x03D8_4ECC_9F9C_8B14, 0x6F1E_15F3_E06E_2BBB, 0x48E2_4B32_73B0_167D];

const DOES_ENTITY_EXIST: u64 = 0xD1F0_E988_2BD4_2914;
/// (vehicle 2 cells, 3 more) as the trainer calls it.
const SET_VEHICLE_ON_GROUND_PROPERLY: u64 = 0xFE1F_80AD_8D9C_CCDA;
const STATE_EVERY: Duration = Duration::from_millis(50);
/// A vehicle puppet farther than this (m) from where it should be is put there at once; nearer,
/// the correction is spread over a few frames (interp::Smooth).
const CAR_SNAP: f32 = 15.0;
/// How often a mirrored entity is checked to still exist (player puppets: every tick).
const ALIVE_EVERY: Duration = Duration::from_millis(250);
/// A joiner that lost the host tries again this many times, this far apart.
const REJOIN_TRIES: u8 = 4;
const REJOIN_EVERY: Duration = Duration::from_secs(6);
/// How often our look (sizes and clothes) is read for changes.
const LOOK_EVERY: Duration = Duration::from_secs(3);
/// The script-thread tick runs at most this often.
const TICK_EVERY: Duration = Duration::from_millis(9);
/// Players nearer than this (m) to an earlier one add no scan of their own; the radius grows by it.
const MERGE_SCAN: f32 = 60.0;
const SNAPSHOT_EVERY: Duration = Duration::from_millis(100);
const WORLD_EVERY: Duration = Duration::from_secs(1);
/// A mirrored entity heard nothing of (no sample, no interest naming it) this long is dropped.
const MIRROR_GONE: Duration = crate::mirror::GONE_AFTER;
const RESPAWN_AFTER: Duration = Duration::from_secs(5);
/// After a fatal multiplayer hit the game's own death and respawn run first (its wasted screen and
/// fade take several seconds): only a player still dead this long later is revived in place.
const LOCAL_RESPAWN_DELAY: Duration = Duration::from_secs(15);
const LOCAL_RESPAWN_RETRY: Duration = Duration::from_secs(1);
const LOCAL_RESPAWN_MAX_ATTEMPTS: u8 = 5;
const CHAT_KEEP: usize = 8;
/// Shared cars (/mpcar and peer cars) the host keeps at once.
const SHARED_CARS: usize = 16;
/// How often a joiner looks for the car the trainer just made.
const SHARE_SCAN: Duration = Duration::from_millis(250);
/// After one of our own spawns, the trainer journal is not news.
const SHARE_QUIET: Duration = Duration::from_millis(500);
/// Past this many remembered own or unshared cars, the ones that are gone are forgotten.
const OWN_CARS_CHECK: usize = 16;
/// Puppets in Jason's story model at once; more get the neutral person.
const MAX_STORY_PUPPETS: usize = 3;
/// The action a dead player's puppet plays (from the trainer's act list).
const DEAD_ACTION: &str = "play_dead";
const SET_ENTITY_HEALTH: u64 = 0x7420_54EA_53D8_9812;
const SET_ENTITY_INVINCIBLE: u64 = 0x3BD9_0347_5A3C_78C9;
const GET_PED_IN_VEHICLE_SEAT: u64 = 0x8F49_AC99_44BF_22DD;
static PLAYER_BLIPS: Mutex<BTreeMap<u8, PlayerBlip>> = Mutex::new(BTreeMap::new());
static PLAYER_BLIP_CHECK: Mutex<Option<Instant>> = Mutex::new(None);
static PLAYER_BLIP_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);
static PLAYER_CAR_VISIBILITY_CHECK: Mutex<Option<Instant>> = Mutex::new(None);
static PLAYER_CAR_VISIBILITY_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);
static HOST_PAUSE_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);
/// `host_pause=0` turns off the forced-unpause behavior.
pub static HOST_PAUSE: AtomicBool = AtomicBool::new(true);

/// The `host_pause` setting: on unless it is explicitly 0/off/false/no.
pub fn host_pause_setting(value: Option<&str>) -> bool {
    value.is_none_or(|v| !matches!(v.trim(), "0" | "off" | "false" | "no"))
}

/// A host with a remote player must not pause the shared world. A joiner, a host alone, or
/// `host_pause=0` gets the normal game pause.
pub fn host_pause_keeps_world_running(role: Option<Role>, peers: usize, enabled: bool) -> bool {
    role == Some(Role::Host) && peers > 0 && enabled
}

/// The native calls that keep the hosted game running. Tests use a recorder in their place.
trait PauseNatives {
    /// The game script thread our tick runs on (the host elects one; it can change).
    fn thread_id(&mut self) -> Option<u64>;
    fn set_script_pausable(&mut self, pausable: bool) -> bool;
    fn set_game_paused(&mut self, paused: bool) -> bool;
}

struct GamePauseNatives<'a>(&'a Host);

impl PauseNatives for GamePauseNatives<'_> {
    fn thread_id(&mut self) -> Option<u64> {
        self.0.native(GET_ID_OF_THIS_THREAD, &[]).ok().map(|r| u64::from(r[0] as u32))
    }

    fn set_script_pausable(&mut self, pausable: bool) -> bool {
        self.0.native(SET_THIS_SCRIPT_CAN_BE_PAUSED, &[u64::from(pausable)]).is_ok()
    }

    fn set_game_paused(&mut self, paused: bool) -> bool {
        self.0.native(SET_GAME_PAUSED, &[u64::from(paused)]).is_ok()
    }
}

const GET_ID_OF_THIS_THREAD: u64 = 0x9410_969F_AAAD_A3CB;
/// The game script threads we made unpausable (our tick runs on one of them); each gets its pause
/// back as soon as the gate is off and our tick runs on it again (unload waits for that).
static PAUSE_HELD: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// The gate as last applied, for one log line per change.
static PAUSE_GATE: AtomicBool = AtomicBool::new(false);
/// A gap between two frames of our tick longer than this means the game stopped running
/// scripts (a pause, a loading screen): remote puppets snap to their newest state after it.
const PAUSE_GAP: Duration = Duration::from_millis(750);
/// A stop of the game's scripts this long is written to the log.
const STALL_NOTE: Duration = Duration::from_secs(5);

/// `Some(true/false)` means the gate applied and the native calls succeeded/failed. `None` means
/// the gate is off: normal pause behavior; the only native call then gives a thread we held its
/// pause back. `held` is the list of threads we made unpausable.
fn enforce_host_pause(ops: &mut impl PauseNatives, held: &mut Vec<u64>, role: Option<Role>, peers: usize, enabled: bool) -> Option<bool> {
    if !host_pause_keeps_world_running(role, peers, enabled) {
        if !held.is_empty()
            && let Some(id) = ops.thread_id()
            && let Some(i) = held.iter().position(|&t| t == id)
            && ops.set_script_pausable(true)
        {
            held.remove(i);
        }
        return None;
    }
    // false keeps this script ticking through a pause (once per thread), and false unpauses the game
    let script = match ops.thread_id() {
        Some(id) if held.contains(&id) => true,
        Some(id) => {
            let ok = ops.set_script_pausable(false);
            if ok {
                held.push(id);
            }
            ok
        }
        None => false,
    };
    let game = ops.set_game_paused(false);
    Some(script && game)
}

/// Whether a thread still waits for its pause back (unload waits for the tick to give it).
fn pause_held() -> bool {
    !PAUSE_HELD.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
}

/// When our tick last ran (every frame of the game script thread it runs on).
static TICK_SEEN: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the game runs no scripts right now (a pause menu, a loading screen): our tick has
/// not run for `PAUSE_GAP`. The worker then leaves out what waits for the script thread
/// (spawns, reads), so the connection keeps going and friends are not dropped meanwhile.
fn scripts_stopped(seen: Option<Instant>, now: Instant) -> bool {
    seen.is_some_and(|t| now.saturating_duration_since(t) >= PAUSE_GAP)
}

/// The time since our tick's last frame. A long gap (the game paused its scripts: any pause
/// menu, however it was opened or closed, a joiner's own pause, a loading screen) asks for one
/// snap of every remote puppet. Without remote players the pause key state is forgotten.
fn note_tick_gap(s: &mut Shared, gap: Option<Duration>) {
    if s.players.is_empty() {
        s.host_pause_open = false;
        s.host_pause_key_down = false;
    } else if gap.is_some_and(|g| g >= PAUSE_GAP) && s.role.is_some() {
        s.snap_remotes = true;
        s.host_pause_open = false;
        s.pause_gaps += 1;
    }
}

/// Every frame of our tick, before its throttle: the host pause gate, and a snap of the remote
/// puppets after the game stopped running scripts for a while.
fn host_pause_frame(h: &Host, now: Instant) {
    let gap = TICK_SEEN.lock().unwrap_or_else(|p| p.into_inner()).replace(now).map(|t| now.duration_since(t));
    let (role, peers) = with(|s| {
        note_tick_gap(s, gap);
        (s.role, s.players.len())
    });
    let enabled = HOST_PAUSE.load(Ordering::Relaxed);
    let mut held = PAUSE_HELD.lock().unwrap_or_else(|p| p.into_inner());
    if role.is_none() && held.is_empty() && !PAUSE_GATE.load(Ordering::Relaxed) {
        return;
    }
    let pause = enforce_host_pause(&mut GamePauseNatives(h), &mut held, role, peers, enabled);
    drop(held);
    if pause == Some(false) && !HOST_PAUSE_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
        h.log("error: could not keep the hosted game running while paused");
    }
    let on = pause.is_some();
    if PAUSE_GATE.swap(on, Ordering::Relaxed) != on {
        h.log(if on {
            "Altify MP: a friend is in your world: script pauses no longer pause your game (host_pause=0 turns this off)"
        } else {
            "Altify MP: script pauses pause your game again"
        });
    }
}

const IS_PED_AIMING: u64 = 0x4A30_2195_3243_129D;
const IS_PED_SHOOTING: u64 = 0x32F8_0E5E_CB9E_97D7;
const GET_GAMEPLAY_CAM_COORD: u64 = 0xF467_A691_A6AC_DFDF;
const GET_GAMEPLAY_CAM_ROT: u64 = 0xA7D6_A859_FDAD_2D4A;
/// How far out along the camera our aim point is put (m).
const AIM_REACH: f32 = 40.0;
/// A puppet's aim moves when its player's moves more than this (m), and is given again this often.
const AIM_MOVE: f32 = 1.0;
const AIM_AGAIN: Duration = Duration::from_millis(700);
/// A held trigger counts a shot this often; a shot keeps the firing pose this long; a puppet
/// fires its waiting shots this far apart, and at most this many wait.
const SHOT_EVERY: Duration = Duration::from_millis(110);
const FIRE_POSE: Duration = Duration::from_millis(350);
const PUPPET_SHOT_EVERY: Duration = Duration::from_millis(80);
const MAX_SHOTS_DUE: u8 = 10;
/// While a puppet has shots to fire, its standing aim is given again only when the point moved
/// this far (m) or after this long. Every aiming order starts the game's aiming task over, and a
/// task that has just started does not fire: the shot itself goes to the newest point anyway.
const AIM_MOVE_FIRING: f32 = 6.0;
const AIM_AGAIN_FIRING: Duration = Duration::from_millis(3000);
/// A puppet aims only while its player moves slower than this (m/s) and it is not this far (m)
/// behind.
const AIM_MAX_SPEED: f32 = 2.6;
const AIM_MAX_BEHIND: f32 = 2.5;
/// Slower than this (m/s) a player counts as standing: its puppet aims whenever it does.
const AIM_STAND_SPEED: f32 = 0.5;
/// A walking puppet's aim point is sent again when it moved this far (m), and its aiming walk is
/// given again this often (each new aiming walk starts with a pause).
const AIM_MOVE_WALKING: f32 = 4.0;
const AIM_RETASK: Duration = Duration::from_millis(1500);
const AIM_CLOSE: f32 = 0.8;
/// A puppet that just raised its weapon shoots this long after (the aim task has to be running).
const AIM_SETTLE: Duration = Duration::from_millis(250);
/// `armed_rule=1` (settings): how an armed puppet moves. See `aim_wanted`.
/// With it a puppet that aims or fires on the move may fall this far (m) behind before it lowers
/// its weapon to catch up, gets this much room (m) before it is put on the spot, for this long
/// after it last aimed, and shots wait this long for the weapon to come up again.
const AIM_BEHIND_RUN: f32 = 3.5;
const AIM_ROOM: f32 = 8.0;
const AIM_ROOM_FOR: Duration = Duration::from_secs(4);
const SHOT_WAIT: Duration = Duration::from_millis(800);
/// Speed matched catch up (`armed_rule=1`): a puppet more than CHASE_FROM m behind moves at its
/// player's speed plus what closes the rest of the gap in CHASE_IN s, at most CHASE_MAX m/s.
const CHASE_FROM: f32 = 0.5;
const CHASE_IN: f32 = 1.2;
const CHASE_MAX: f32 = 6.5;
const IS_BULLET_IN_AREA: u64 = 0x788D_2861_39AD_02CF;
const IS_ENTITY_IN_AIR: u64 = 0xB68D_FF49_7791_C813;
const ADD_EXPLOSION: u64 = 0x6256_DACF_8290_A709;
/// How long a puppet is left to get out of a car before it is steered again.
const LEAVE_FOR: Duration = Duration::from_millis(2500);
/// Name tags follow the players: the HUD is redrawn this often while in a world.
const REDRAW_EVERY: Duration = Duration::from_millis(50);
/// How long `/players` keeps the list on screen.
pub const LIST_FOR: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalRespawn {
    due: Instant,
    next_attempt: Instant,
    attempts: u8,
}

impl LocalRespawn {
    fn new(now: Instant) -> Self {
        let due = now + LOCAL_RESPAWN_DELAY;
        Self {
            due,
            next_attempt: due,
            attempts: 0,
        }
    }
}

fn clear_local_respawn(s: &mut Shared) {
    s.local_respawn = None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalRespawnStep {
    Wait,
    Clear,
    Revive(u8),
    GiveUp,
}

fn damage_respawn(hp: u32, hurt: u32, now: Instant) -> (u32, Option<LocalRespawn>) {
    let remaining = hp.saturating_sub(hurt);
    let respawn = (hp > 0 && remaining == 0).then(|| LocalRespawn::new(now));
    (remaining, respawn)
}

/// GET_PED_MAX_HEALTH returns an int in the low half of its cell: none unless it is above zero.
fn ped_max_health(cell: u64) -> Option<u32> {
    let hp = cell as u32 as i32;
    (hp > 0).then_some(hp as u32)
}

/// `health`: our health this tick, or None when the game did not give it (then nothing changes:
/// an unread health is not a dead player).
fn local_respawn_step(
    respawn: Option<LocalRespawn>,
    now: Instant,
    health: Option<u32>,
) -> (Option<LocalRespawn>, LocalRespawnStep) {
    let Some(mut respawn) = respawn else {
        return (None, LocalRespawnStep::Wait);
    };
    let Some(health) = health else {
        return (Some(respawn), LocalRespawnStep::Wait);
    };
    if health > 0 {
        return (None, LocalRespawnStep::Clear);
    }
    if now < respawn.due || now < respawn.next_attempt {
        return (Some(respawn), LocalRespawnStep::Wait);
    }
    if respawn.attempts >= LOCAL_RESPAWN_MAX_ATTEMPTS {
        return (None, LocalRespawnStep::GiveUp);
    }
    respawn.attempts += 1;
    respawn.next_attempt = now + LOCAL_RESPAWN_RETRY;
    (Some(respawn), LocalRespawnStep::Revive(respawn.attempts))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Puppet {
    None,
    Live([u64; 2]),
    Failed(Instant),
}

impl Remote {
    fn new(name: String, model: String) -> Self {
        Remote { name, model, track: Track::default(), last: None, puppet: Puppet::None, puppet_model: String::new(), anim: String::new(), anim_applied: String::new(), screen: None, car: Puppet::None, car_model: 0, walk: Walk::default(), health_base: None, dead: false, outfit_applied: 0, look: String::new(), look_applied: String::new(), seated_in: None, weapon_applied: None, aim_applied: None, aim_at: None, aim_since: None, catching_up: false, leaving: None, car_smooth: Smooth::default(), snap: false, killed: false, shots_seen: None, shots_due: 0, shot_last: None, shots_fired: 0, shots_refused: 0, shots_forgot: 0, shots_noted: None, seen_shooting: 0, seen_bullets: 0, car_at: None, car_lurch: 0.0 }
    }
}

pub struct Remote {
    pub name: String,
    pub model: String,
    track: Track,
    pub last: Option<PlayerState>,
    puppet: Puppet,
    /// The model the puppet was made from (respawn when the skin changes).
    puppet_model: String,
    anim: String,
    anim_applied: String,
    pub screen: Option<(f32, f32)>,
    /// The vehicle puppet while this player drives, and its model.
    car: Puppet,
    car_model: u64,
    walk: Walk,
    /// The outfit our puppet wears (0 none put on yet).
    outfit_applied: u32,
    /// The weapon our puppet was given.
    weapon_applied: Option<u32>,
    /// The car (stream id + 1), the seat and our copy of that car our puppet was put in.
    seated_in: Option<(u16, i8, [u64; 2])>,
    /// The vehicle puppet's shown pose (corrections spread over frames).
    car_smooth: Smooth,
    /// Put the puppet on the newest sample once, after a local pause.
    snap: bool,
    /// A killing blow on our puppet was passed on (once per puppet).
    killed: bool,
    /// The player's shot count last seen, the shots our puppet still has to fire, and its last one.
    shots_seen: Option<u8>,
    shots_due: u8,
    shot_last: Option<Instant>,
    /// Shots our puppet fired (for /mpdebug); ticks the game said the puppet itself was shooting,
    /// and ticks a bullet was in the air near it (testing, counted while it aims).
    pub shots_fired: u32,
    /// Shots the trainer did not take yet (asked again), and shots given up (the weapon was down).
    pub shots_refused: u32,
    pub shots_forgot: u32,
    /// When the player's shot count last went up (`armed_rule=1`: shots wait SHOT_WAIT for the weapon).
    shots_noted: Option<Instant>,
    pub seen_shooting: u32,
    pub seen_bullets: u32,
    /// The vehicle puppet's last placed spot and time, and since the last /mpdebug the worst
    /// difference between a frame's step and the step its speed calls for (m): a lurch or a stall.
    car_at: Option<(f64, [f32; 3])>,
    pub car_lurch: f32,
    /// The player's look (sizes and clothes) and the one our puppet has.
    look: String,
    look_applied: String,
    /// The puppet's full health (read once), and whether it was laid down for a dead player.
    health_base: Option<u32>,
    dead: bool,
    /// The aim our puppet was given (point, firing) and when (given again now and then while it
    /// stands aiming); and when it was told to get out of a car (no steering while it does).
    aim_applied: Option<([f32; 3], bool)>,
    aim_at: Option<Instant>,
    /// Since when the puppet has been aiming without a break.
    aim_since: Option<Instant>,
    /// The puppet fell behind while aiming and walks unarmed-style until it has caught up.
    catching_up: bool,
    leaving: Option<Instant>,
}

/// The cars a peer makes in its own world, shared through the host.
///
/// A trainer spawn writes the journal in `carpool`. The script thread finds the new car near
/// the player and queues one share. The host makes its copy (a normal local vehicle) and the
/// mirror sends that copy to everyone except the owner. A share id is stable for the car's life.
#[derive(Default)]
struct CarShare {
    /// Host: the joiner that made each local copy.
    owners: HashMap<[u64; 2], u8>,
    /// Host: (owner slot, share id) -> the host's local copy.
    peers: BTreeMap<(u8, u16), [u64; 2]>,
    /// Host: shares waiting for the worker to make a copy.
    requests: Vec<(u8, u16, u64, [f32; 3], f32)>,
    /// Joiner: share id -> the joiner's own car.
    local: BTreeMap<u16, [u64; 2]>,
    /// Joiner: cars this player made, so one let go of after driving can be shared again when
    /// it is empty again.
    own_cars: HashMap<[u64; 2], u64>,
    /// Joiner: cars whose host copy the host gave up (SharedCarGone): never shared again.
    unshared: HashSet<[u64; 2]>,
    /// Joiner: cars seen before the journal changed (traffic, not a spawn).
    known: HashSet<[u64; 2]>,
    /// Joiner: when each nearby handle was first seen, so a car seen a moment before the
    /// journal is not rejected as old traffic.
    first_seen: HashMap<[u64; 2], Instant>,
    /// Joiner: a journal model to find, and the time to stop looking.
    pending: Option<(u64, Instant)>,
    /// Joiner: a trainer car we were sitting in when its journal arrived. It is shared after we
    /// get out; while we drive it, the normal player car sync is the right one.
    pending_own: Option<([u64; 2], u64)>,
    /// Joiner: the last trainer-journal stamp and model.
    journal: crate::carpool::JournalWatch,
    /// Joiner: our own vehicle spawns write the journal too: how many are under way, and when the
    /// last one ended (a spawn can block for seconds, so its start time alone is not enough).
    plugin_spawning: u32,
    plugin_spawn: Option<Instant>,
    /// When the script thread last looked.
    scan: Option<Instant>,
    /// Next share id (never 0).
    next_id: u16,
    /// Joiner: messages for the worker: (share, or the id alone for a removal).
    out: Vec<ShareOut>,
    /// Host: copies the game destroyed; the worker tells their owners.
    gone: Vec<(u8, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ShareOut {
    Share { id: u16, model: u64, pos: [f32; 3], heading: f32 },
    Gone(u16),
}

struct Mirror {
    vehicle: bool,
    model: u64,
    track: Track,
    seen: Instant,
    puppet: Puppet,
    walk: Walk,
    /// Vehicles: the host's paint hash (0 unknown) and whether ours got it; the mirrored ped
    /// driving it (NO_DRIVER for none).
    paint: u32,
    painted: bool,
    driver: u16,
    /// Peds: seated in our copy of a mirrored vehicle (the game drives them with it).
    seated: bool,
    smooth: Smooth,
    /// When the puppet was last seen to exist.
    checked: Option<Instant>,
    /// A parked vehicle: how far our ground puts it from the host's height (the host's world may
    /// not have the ground loaded there, so its height can be off), once it was settled.
    ground: GroundFix,
}

/// Slower than this (m/s), a mirrored vehicle stands still: it is put on our ground.
const PARKED_SPEED: f32 = 0.5;
/// A ground fix bigger than this (m) is not trusted (a bridge, a tunnel, a probe that missed).
const GROUND_FIX_MAX: f32 = 8.0;
/// The parked fix is tried again after this long (the ground may stream in later).
const GROUND_FIX_RETRY: Duration = Duration::from_secs(3);

/// A moving mirrored car's height: our ground under it plus the ride height of its model, when
/// that is within MOVING_FIX_MAX of the host's height (a jump, a bridge or a missed probe keeps
/// the host's).
fn moving_car_z(host_z: f32, ground: Option<f32>, ride: f32) -> f32 {
    match ground.map(|g| g + ride).filter(|z| z.is_finite() && (z - host_z).abs() <= MOVING_FIX_MAX) {
        Some(z) => z,
        None => host_z,
    }
}

/// How far a moving mirrored car may be put from the host's height.
const MOVING_FIX_MAX: f32 = 4.0;

/// Mirrored cars set down (or up) more than 0.5 m onto our ground, for /mpdebug.
static GROUND_FIXES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The height correction of a parked mirrored vehicle: the host's world may not have the ground
/// loaded where it is (a car made for a joiner far from the host), so its height there can float.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroundFix {
    /// Added to the host's height while parked.
    dz: f32,
    /// When it was last settled (None: not yet, or moving).
    at: Option<Instant>,
}

impl GroundFix {
    /// What to do this frame: `Some(true)` settle it on our ground now (then `settled`), else the
    /// height to place it at.
    fn plan(&mut self, parked: bool, z: f32, now: Instant) -> (bool, f32) {
        if !parked {
            *self = GroundFix::default();
            return (false, z);
        }
        let due = self.at.is_none_or(|t| now.saturating_duration_since(t) >= GROUND_FIX_RETRY);
        (due, z + self.dz)
    }
    /// After settling: where the game put it, against the host's height.
    fn settled(&mut self, host_z: f32, settled_z: Option<f32>, now: Instant) {
        self.at = Some(now);
        if let Some(z) = settled_z.filter(|z| z.is_finite() && (z - host_z).abs() <= GROUND_FIX_MAX) {
            self.dz = z - host_z;
        }
    }
}

impl Mirror {
    fn new(vehicle: bool, model: u64, now: Instant) -> Self {
        Mirror { vehicle, model, track: Track::default(), seen: now, puppet: Puppet::None, walk: Walk::default(), paint: 0, painted: false, driver: NO_DRIVER, seated: false, smooth: Smooth::default(), checked: None, ground: GroundFix::default() }
    }
}

/// How a puppet is being moved: the game walks it (a go-to task with gravity, collision and
/// its own animation); we only steer, and snap it when it falls far behind.
#[derive(Default, Clone, Copy, Debug)]
pub struct Walk {
    /// When the last task was given, and its pace (0 idle, 1 walk, 2 run, 3 sprint).
    tasked: Option<Instant>,
    pace: u8,
    /// The last heading an idle puppet was turned to.
    idle_heading: Option<f32>,
    /// Checked once after spawn: moved out of any car it spawned in.
    settled: bool,
    /// Distance from where it should be, last tick (m), and the worst since /mpdebug.
    pub error: f32,
    pub worst: f32,
    pub snaps: u32,
    /// Where the puppet really is, last tick.
    pub at: [f32; 3],
    /// The fastest its player went lately, and when: a puppet still closing the gap after a run
    /// keeps the run's room for a few seconds after its player stopped.
    peak: f32,
    peak_at: Option<Instant>,
    /// `armed_rule=1`: when it last had its weapon up (it keeps AIM_ROOM for a while after), and
    /// whether a standing puppet was sent the last bit to its spot (it is turned once there).
    aimed: Option<Instant>,
    closing: bool,
    /// The last tick (the time step of a height blend).
    ticked: Option<Instant>,
    /// Its player is in the air and it is carried along the track (no walking meanwhile).
    carried: bool,
    /// It stands on another level than its grounded player (since `off_level`) and is being
    /// brought to the ground at the player's height; when the ground was last asked for.
    lifting: bool,
    off_level: Option<Instant>,
    probed: Option<Instant>,
    /// Where a blend last put it: the next step goes on from there, whatever the game did with
    /// it in between (a ped lifted a few centimetres is pulled back onto its ground).
    held: Option<[f32; 3]>,
    /// Times it was carried or brought to another level (blended, not a snap).
    pub lifts: u32,
    /// When its player came back from the dead, and when its pace last changed (snap log).
    pub revived: Option<Instant>,
    paced: Option<Instant>,
    /// The distance behind last tick, and how fast it changes (m/s, smoothed; below 0 it closes).
    err_prev: Option<f32>,
    rate: f32,
    /// Since when it has been past its room (it is snapped only after OVER_FOR of that).
    over: Option<Instant>,
    /// Its own ground speed against its player's, summed while the player walks (index 0) or runs
    /// (1) steadily: (own m, player's m). `/mpdebug` shows the ratio.
    pub paced_by: [(f32, f32); 2],
}

/// What the mirrored world costs this game's script thread since the last `/mpdebug`: as host,
/// the natives of the snapshots (the clock and weather, a heading and a velocity per entity, a
/// driver per car) and what the last one streamed; as joiner, the mirrored people and cars it
/// spawned and deleted.
#[derive(Debug, Default)]
pub struct MirrorCost {
    pub host_natives: u64,
    pub streamed: (u32, u32),
    pub spawns: u64,
    pub deletes: u64,
    pub since: Option<Instant>,
}

impl MirrorCost {
    /// The `/mpdebug` line, rates over the time since `since` (or the totals, the first time).
    pub fn line(&self, now: Instant) -> String {
        let Some(secs) = self.since.map(|t| now.duration_since(t).as_secs_f64()).filter(|s| *s >= 0.5) else {
            return format!("mirror cost so far: host {} natives, streaming {} people and {} cars; joiner {} spawns, {} deletes", self.host_natives, self.streamed.0, self.streamed.1, self.spawns, self.deletes);
        };
        let per = |n: u64| n as f64 / secs;
        format!(
            "mirror cost over {secs:.0} s: host {:.0} natives/s, streaming {} people and {} cars; joiner {:.2} spawns/s, {:.2} deletes/s ({:.0} and {:.0} a minute)",
            per(self.host_natives),
            self.streamed.0,
            self.streamed.1,
            per(self.spawns),
            per(self.deletes),
            per(self.spawns) * 60.0,
            per(self.deletes) * 60.0
        )
    }
}

#[derive(Default)]
pub struct Shared {
    /// /mpdebug: what the mirrored world costs the script thread.
    pub mirror_cost: MirrorCost,
    pub role: Option<Role>,
    pub me: Option<u8>,
    pub status: String,
    pub found_by: &'static str,
    pub own: Option<PlayerState>,
    pub own_ped: [u64; 2],
    /// What our in the air flag was made of, last tick: (sent, the game's answer, m over our ground).
    own_air: (bool, bool, Option<f32>),
    /// The model key we started with (the default character), for "jason".
    pub own_model_key: u64,
    pub in_vehicle: bool,
    /// The vehicle we are using (handle), so the host does not stream it twice.
    pub own_vehicle: [u64; 2],
    pub players: BTreeMap<u8, Remote>,
    mirrors: HashMap<(bool, u16), Mirror>,
    /// Host: the latest mirrored world, built by the tick, and our clock (ms) when it was read.
    snapshot: Option<(u32, Vec<EntPed>, Vec<EntVeh>)>,
    /// Host: the clock and weather read by the tick.
    world_now: Option<(u8, u8, u8, u32)>,
    /// Joiner: the host's clock and weather, and what was applied.
    world: Option<(u8, u8, u8, u32)>,
    world_applied: Option<(u8, u32)>,
    /// We froze the weather to the host's: unfreeze it once after leaving.
    weather_held: bool,
    /// Joiner: our own clock and weather before the host's were put on, given back after leaving.
    world_saved: Option<(u8, u8, u32)>,
    /// Our name in this world, for the list.
    pub my_name: String,
    /// Vehicles of ours that went away with their world while we sat in them: deleted once we are out.
    kept: Vec<[u64; 2]>,
    /// Our shots so far (sent in every state), whether we were shooting last tick, and our last shot.
    shots: u8,
    was_shooting: bool,
    shot_at: Option<Instant>,
    pub chat: VecDeque<(String, String, Instant)>,
    pub typing: Option<String>,
    /// The player list shows until then (/players, or the chat key's list).
    pub list_until: Option<Instant>,
    /// Per peer: "direct 3 ms", "relay 40 ms" or "connecting".
    pub paths: BTreeMap<u8, String>,
    /// /mpdebug: bytes a second per link and kind, a line each.
    pub traffic: Vec<String>,
    to_delete: Vec<[u64; 2]>,
    /// place_entity results since the last /mpdebug: (ok, last error).
    pub placed: (u32, i32),
    /// Puppets the game took away under us (found gone, made again).
    pub lost: u32,
    /// When our outfit was last read.
    outfit_read: Option<Instant>,
    /// `/mphurt`: damage to give a puppet on the next tick (testing).
    test_hurt: Option<(u8, u32)>,
    /// `mpboom <slot>`: blow up that player's car puppet (0: our own car), for testing.
    test_boom: Option<u8>,
    /// Damage others did to us, still to take from our own health (script thread).
    pending_hurt: u32,
    /// A fatal multiplayer hit we are waiting to restore, unless the game respawns us first.
    local_respawn: Option<LocalRespawn>,
    /// The host closed its pause screen: put every remote puppet on its newest state once.
    snap_remotes: bool,
    /// The host's pause screen, as toggled by the pause key; the next press closes it.
    host_pause_open: bool,
    /// The pause key is held. Repeats do not toggle the state again.
    host_pause_key_down: bool,
    /// Script pauses seen (gaps in our tick) and snaps done after a pause, for /mpdebug.
    pause_gaps: u32,
    pause_snaps: u32,
    /// Hits on remote players' puppets seen by the tick: (slot, amount), sent by the worker.
    hits_out: Vec<(u8, u16)>,
    /// Host: the streamed vehicles' handles by id, and paint hashes read per handle.
    veh_handles: HashMap<u16, [u64; 2]>,
    paints: HashMap<[u64; 2], u32>,
    /// Host: cars made for /mpcar (streamed like any vehicle), oldest first.
    shared_cars: Vec<[u64; 2]>,
    /// Host: /mpcar requests waiting for the worker: (model, pos, heading).
    car_requests: Vec<(u64, [f32; 3], f32)>,
    /// Peer cars: detection, the host's copies, and their stable ids.
    carpool: CarShare,
    /// Joiner: a car model's height over the ground when it stands (learnt from mirrored cars
    /// set down on our ground), for placing moving mirrored cars of that model on our ground.
    car_ride: HashMap<u64, f32>,
    /// `/mpcam`: a test camera on a remote player's puppet.
    pub cam: Option<CamFollow>,
    /// /skin by name: (probe ped, model name), its key read by the tick.
    model_probe: Option<([u64; 2], String, Option<u64>)>,
}

pub static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
pub static STOP: AtomicBool = AtomicBool::new(false);

pub fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|p| p.into_inner());
    f(g.get_or_insert_with(Shared::default))
}

/// Host: a local copy of a peer's car is no longer in the shared list. Returns its owner and id
/// when it was a peer car, so the owner can be told.
fn forget_shared(s: &mut Shared, car: [u64; 2]) -> Option<(u8, u16)> {
    s.carpool.owners.remove(&car);
    let key = s.carpool.peers.iter().find(|(_, v)| **v == car).map(|(k, _)| *k)?;
    s.carpool.peers.remove(&key);
    Some(key)
}

/// The host pause key. The first press opens the screen, the next press closes it and asks for
/// one snap of every remote puppet. Key auto-repeat does not toggle twice.
pub fn host_pause_key(s: &mut Shared, down: bool) -> bool {
    if !down {
        s.host_pause_key_down = false;
        return false;
    }
    if s.host_pause_key_down || s.role != Some(Role::Host) || s.players.is_empty() {
        return false;
    }
    s.host_pause_key_down = true;
    if s.host_pause_open {
        s.host_pause_open = false;
        s.snap_remotes = true;
        true
    } else {
        s.host_pause_open = true;
        false
    }
}

/// Consume the host's snap request once. Returns how many remote puppets it marked.
pub(crate) fn apply_snap_requests(s: &mut Shared) -> usize {
    if !std::mem::take(&mut s.snap_remotes) {
        return 0;
    }
    for r in s.players.values_mut() {
        r.snap = true;
    }
    s.players.len()
}

/// Consume one puppet's snap flag, resetting its vehicle interpolation on the first tick.
fn begin_snap(r: &mut Remote) -> bool {
    let snap = std::mem::take(&mut r.snap);
    if snap {
        r.car_smooth.reset();
    }
    snap
}

/// A scripted camera that keeps a puppet in view: `angle` degrees off its facing, `dist` m away,
/// `height` m up. The yaw follows the puppet's heading slowly, so the shot does not jerk.
#[derive(Clone, Copy, Debug)]
pub struct CamFollow {
    pub slot: u8,
    pub angle: f32,
    pub dist: f32,
    pub height: f32,
    yaw: Option<f32>,
    id: u64,
    off: bool,
}

impl CamFollow {
    pub fn new(slot: u8, angle: f32, dist: f32, height: f32) -> Self {
        CamFollow { slot, angle, dist, height, yaw: None, id: 0, off: false }
    }
}

const CREATE_CAM: u64 = 0x15B9_93B9_A832_0786;
const DESTROY_CAM: u64 = 0x2802_AEBA_B198_1F49;
const SET_CAM_COORD: u64 = 0x611B_6219_0611_82BE;
const SET_CAM_ROT: u64 = 0xF528_78E6_9C20_597E;
const SET_CAM_ACTIVE: u64 = 0x9EC7_FF37_78D6_A435;
const RENDER_SCRIPT_CAMS: u64 = 0x1B6B_D1B0_CCD7_EE98;

/// `/mpcam <slot> [angle dist height]` or `/mpcam off`.
pub fn cam_verb(rest: &str) -> String {
    let w: Vec<&str> = rest.split_whitespace().collect();
    with(|s| match w.as_slice() {
        ["off"] => {
            if let Some(c) = s.cam.as_mut() {
                c.off = true;
            }
            "camera back on you".into()
        }
        [slot, more @ ..] => {
            let Ok(slot) = slot.parse::<u8>() else { return "mpcam <slot> [angle dist height] | off".into() };
            let num = |i: usize, d: f32| more.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
            let id = s.cam.map_or(0, |c| c.id);
            s.cam = Some(CamFollow { id, ..CamFollow::new(slot, num(0, 90.0), num(1, 8.0), num(2, 2.5)) });
            format!("camera on #{slot}")
        }
        _ => "mpcam <slot> [angle dist height] | off".into(),
    })
}

/// Script thread: moves the test camera, or lets it go.
fn cam_tick(h: &Host, s: &mut Shared) {
    let n = |id: u64, a: &[u64]| h.native(id, a).ok();
    let Some(c) = s.cam.as_mut() else { return };
    if c.off {
        if c.id != 0 {
            n(RENDER_SCRIPT_CAMS, &[0, 0, 0, 1, 0, 0]);
            n(DESTROY_CAM, &[c.id, 0]);
        }
        s.cam = None;
        return;
    }
    let Some(r) = s.players.get(&c.slot) else { return };
    let (at, heading) = (r.walk.at, r.last.map_or(0.0, |l| l.heading));
    if at == [0.0; 3] {
        return;
    }
    if c.id == 0 {
        c.id = n(CREATE_CAM, &[0x0192_86A9, 0]).map_or(0, |r| r[0] & 0xffff_ffff);
        if c.id == 0 || c.id == 0xffff_ffff {
            c.id = 0;
            return;
        }
    }
    let target = heading + c.angle;
    let yaw = match c.yaw {
        Some(y) => (y + ((target - y + 540.0).rem_euclid(360.0) - 180.0) * 0.004).rem_euclid(360.0),
        None => target,
    };
    c.yaw = Some(yaw);
    let d = yaw.to_radians();
    let pos = [at[0] - d.sin() * c.dist, at[1] + d.cos() * c.dist, at[2] + c.height];
    let p = crate::ws_api::v3(pos);
    n(SET_CAM_COORD, &[c.id, p[0], p[1], 0]);
    let pitch = -(c.height - 0.8).atan2(c.dist).to_degrees();
    let rot = crate::ws_api::v3([pitch.to_radians(), 0.0, (yaw + 180.0).to_radians()]);
    n(SET_CAM_ROT, &[c.id, rot[0], rot[1], 2, 0]);
    n(SET_CAM_ACTIVE, &[c.id, 1]);
    n(RENDER_SCRIPT_CAMS, &[1, 0, 0, 1, 0, 0]);
}

/// Work for the worker, from verbs and keys.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Host(String),
    Join(String, Option<std::net::SocketAddr>),
    Leave,
    Say(String),
    Skin(String),
    Anim(String),
    /// `/mpcar [model key]`: a car for everyone, from the host's world.
    Car(Option<u64>),
    /// `/kick <name>` (host).
    Kick(String),
    /// An `/e` line the player typed (the trainer plays it here; the others see it on our puppet).
    Emote(String),
    /// `/mpdev <text>` (cleaned), `/mpdiag`: the dev link.
    DevNote(String),
    DevDiag,
}

pub static CMDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());

pub fn queue(c: Cmd) {
    CMDS.lock().unwrap_or_else(|p| p.into_inner()).push(c);
}

fn secs(t0: Instant, t: Instant) -> f64 {
    t.duration_since(t0).as_secs_f64()
}

fn epoch() -> Instant {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *T0.get_or_init(Instant::now)
}

/// Our clock for the samples we send (ms since the plugin started, wrapping).
fn clock_ms(now: Instant) -> u32 {
    (now.duration_since(epoch()).as_millis() & 0xffff_ffff) as u32
}

/// `snap_log=1` in the settings: every snap of a puppet on foot is logged with its numbers (testing).
static SNAP_LOG: AtomicBool = AtomicBool::new(false);
/// The in the air flag we last sent (logged when it changes, with `snap_log=1`).
static OWN_AIR: AtomicBool = AtomicBool::new(false);

/// Whether our player counts as off the ground: the game's own answer, or its origin more than
/// AIR_OVER m over the ground of our world (a standing ped's origin is about 1 m up). No ground
/// found: the game's answer alone.
const AIR_OVER: f32 = 2.5;
fn off_ground(native: bool, over: Option<f32>) -> bool {
    native || over.is_some_and(|o| o > AIR_OVER)
}
/// `shot_gap_ms` in the settings (testing): how far apart a puppet fires its waiting shots.
static SHOT_GAP_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(PUPPET_SHOT_EVERY.as_millis() as u32);

/// `armed_rule` in the settings: 0 the round 13 rule, 1 run and raise (the default; see `aim_wanted`).
static ARMED_RULE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

fn armed_rule() -> u8 {
    ARMED_RULE.load(Ordering::Relaxed)
}

fn armed_rule_setting(v: Option<&str>) -> u8 {
    // rule 1 is the default since round 19 (fewer snaps, far fewer shots forgotten); 0 asks for
    // the round 13 rule
    u8::from(!v.is_some_and(|v| v.trim() == "0"))
}

fn shot_gap() -> Duration {
    Duration::from_millis(u64::from(SHOT_GAP_MS.load(Ordering::Relaxed)))
}

/// The `shot_gap_ms` setting: 40 to 1000 ms, else the default.
fn shot_gap_setting(v: Option<&str>) -> u32 {
    v.and_then(|v| v.trim().parse::<u32>().ok()).filter(|ms| (40..=1000).contains(ms)).unwrap_or(PUPPET_SHOT_EVERY.as_millis() as u32)
}

/// Whether we are in someone else's world: read on every script frame, before any lock.
static JOINED: AtomicBool = AtomicBool::new(false);

fn f(x: f32) -> u64 {
    u64::from(x.to_bits())
}

fn pose(s: &PlayerState) -> Pose {
    Pose { pos: s.pos, heading: s.heading, vel: s.vel }
}

// ---------------------------------------------------------------------------------------------
// settings

pub fn net_config(h: &Host) -> NetConfig {
    let mut c = NetConfig::default();
    let on = |k: &str, d: bool| h.setting(k).map_or(d, |v| !matches!(v.trim(), "0" | "off" | "false" | "no"));
    // relay=default|off|custom, relays=https://a,https://b (self-hosted), dns_server=https://...
    // (our own pkarr server instead of n0's): the release defaults are in net.rs (RELAY.md)
    (c.n0_relays, c.relays) = crate::net::relay_settings(h.setting("relay").as_deref(), h.setting("relays").as_deref());
    c.n0_dns = on("dns", true);
    c.dns_server = h.setting("dns_server").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).or(crate::net::DEFAULT_DNS_SERVER.map(String::from));
    c.lan = on("lan", true);
    c.dht = on("dht", true);
    c.mdns = on("mdns", true);
    c.port = h.setting("port").and_then(|p| p.trim().parse().ok()).unwrap_or(crate::net::DEFAULT_PORT);
    // relay_only=1: never a direct path, so other players never see our IP (the relay does)
    c.relay_only = on("relay_only", false);
    if c.relay_only {
        c.lan = false;
        c.mdns = false;
    }
    // a bad network on purpose (testing): sim_lag and sim_jitter in ms one way, sim_loss in percent
    let num = |k: &str| h.setting(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0);
    c.sim = crate::net::Sim { lag_ms: num("sim_lag").min(2000.0) as u32, jitter_ms: num("sim_jitter").min(2000.0) as u32, loss: num("sim_loss").min(90.0) };
    // mirror_rate_direct, mirror_rate_relay (samples a second), mirror_budget_kb (per joiner)
    c.mirror = crate::mirror::MirrorConfig::from_settings(|k| h.setting(k));
    c
}

/// A neutral person every build has: the last resort for "jason".
/// Never our own model: the trainer's per-model body sliders and the partner swap apply to every
/// copy of it (the first live round's puppets came out as giant partners).
/// Round 17: the navy model used before (s_m_x_aa_navycombat_00, 3fdca8bfd9f800ae) aims and holds
/// the weapon but hardly ever fires a forced shot; this one (a_m_y_aa_criminalinnercity_casual_mixed_low_00)
/// fired like Jason's model, as did a police model and a gang model.
const NEUTRAL_KEY: u64 = 0xbe87_b459_db32_5423;

/// Jason's story player model, by its name in the host's ped-models list (resolved on the
/// player's machine; verified live: it spawns Jason).
const JASON_MODEL: &str = "player_story000_01";

/// The leads' model keys (Jason's story model, Lucia's), as players send them.
const STORY_KEYS: [&str; 2] = ["fbf1dae41545b75d", "6b13b6b43f959856"];

/// A story character's model ("jason" or a lead's key): heavy, capped.
fn is_story(model: &str) -> bool {
    model == crate::DEFAULT_MODEL || STORY_KEYS.contains(&model)
}

/// A person the host streams that we may make: never a story lead (heavy: a few at once crashed
/// the game in a soak), whatever a host sends. The players' own puppets are capped apart.
pub fn mirror_ped_ok(model: u64) -> bool {
    model != 0 && !is_story(&format!("{model:016x}"))
}

/// What "jason" spawns as: the `jason_key` setting (hex), else Jason's model name.
fn jason_model(h: &Host) -> String {
    h.setting("jason_key").map(|k| k.trim().to_ascii_lowercase()).filter(|k| k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or_else(|| JASON_MODEL.to_string())
}

fn jason_key(_h: &Host, _own: u64) -> u64 {
    NEUTRAL_KEY
}

fn lan_port(h: &Host) -> u16 {
    h.setting("lan_port").and_then(|p| p.trim().parse().ok()).unwrap_or(crate::lan::LAN_PORT)
}

pub fn my_name(h: &Host) -> String {
    crate::session::clean_name(&h.setting("name").unwrap_or_else(|| "Player".into()))
}

fn skin_key(room: &str) -> String {
    format!("skin.{}", &room[..16.min(room.len())])
}

// ---------------------------------------------------------------------------------------------
// script thread

fn blips_left() -> bool {
    !PLAYER_BLIPS.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
}

fn live(e: Puppet) -> Option<[u64; 2]> {
    match e {
        Puppet::Live(e) if e[0] != 0 => Some(e),
        _ => None,
    }
}

/// The entity the marker follows: the car while its driver is in it, else the ped. If the game
/// has not made the car yet, the ped still gives the player's position; and the other way round.
fn player_blip_entity(ped: Puppet, car: Puppet, driving: bool) -> Option<[u64; 2]> {
    if driving {
        live(car).or_else(|| live(ped))
    } else {
        live(ped).or_else(|| live(car))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BlipLook {
    sprite: u64,
    colour: u64,
}

#[derive(Clone, Copy, Debug)]
struct PlayerBlip {
    blip: u64,
    entity: [u64; 2],
    look: BlipLook,
}

/// A player's colour matches the name tag and the player list. The car and downed icons make the
/// state readable on the pause map, where the smaller name tags are not drawn.
fn player_blip_look(slot: u8, health: Option<u16>, driving: bool) -> BlipLook {
    let sprite = if health == Some(0) {
        BLIP_PLAYER_DOWNED
    } else if driving {
        BLIP_CAR
    } else {
        BLIP_NPC
    };
    BlipLook { sprite, colour: PLAYER_BLIP_COLOURS[usize::from(slot) % PLAYER_BLIP_COLOURS.len()] }
}

#[cfg(test)]
mod player_blip_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[derive(Default)]
    struct FakeBlips {
        next: u64,
        added: Vec<([u64; 2], BlipLook)>,
        updated: Vec<(u64, BlipLook)>,
        removed: Vec<u64>,
        existing: BTreeMap<u64, bool>,
        checks: usize,
        fail_remove: bool,
        fail_update: bool,
    }

    impl FakeBlips {
        fn new() -> Self {
            Self { next: 100, ..FakeBlips::default() }
        }
    }

    impl BlipNatives for FakeBlips {
        fn add_blip(&mut self, entity: [u64; 2], look: BlipLook) -> Option<u64> {
            self.next += 1;
            self.added.push((entity, look));
            self.existing.insert(self.next, true);
            Some(self.next)
        }

        fn update_blip(&mut self, blip: u64, look: BlipLook) -> bool {
            self.updated.push((blip, look));
            !self.fail_update
        }

        fn blip_exists(&mut self, blip: u64) -> bool {
            self.checks += 1;
            self.existing.get(&blip).copied().unwrap_or(false)
        }

        fn remove_blip(&mut self, blip: u64) -> bool {
            self.removed.push(blip);
            if self.fail_remove {
                return false;
            }
            self.existing.insert(blip, false);
            true
        }
    }

    fn state(health: u16, vehicle: u64, ride: u16) -> PlayerState {
        PlayerState { health, vehicle, ride, ..Default::default() }
    }

    fn remote(ped: [u64; 2], health: u16) -> Remote {
        let mut r = Remote::new("remote".into(), "jason".into());
        r.puppet = Puppet::Live(ped);
        r.last = Some(state(health, 0, 0));
        r
    }

    fn sync(ops: &mut FakeBlips, blips: &mut BTreeMap<u8, PlayerBlip>, players: &BTreeMap<u8, Remote>, active: bool) {
        sync_player_blips(ops, blips, players, active, false);
    }

    #[test]
    fn one_blip_per_peer_gets_its_own_colour_and_is_removed_on_leave() {
        let mut players = BTreeMap::new();
        players.insert(1, remote([10, 1], 100));
        players.insert(2, remote([20, 1], 100));
        let mut blips = BTreeMap::new();
        let mut ops = FakeBlips::new();

        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.added, vec![([10, 1], player_blip_look(1, Some(100), false)), ([20, 1], player_blip_look(2, Some(100), false))], "one blip per joined peer");
        assert_ne!(ops.added[0].1.colour, ops.added[1].1.colour, "players get different colours");
        assert_eq!(blips.len(), 2);
        assert_eq!(blips.get(&1).map(|b| b.entity), Some([10, 1]));
        assert_eq!(blips.get(&2).map(|b| b.entity), Some([20, 1]));

        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.added.len(), 2, "a second tick must not add a duplicate blip");
        assert_eq!(ops.updated.len(), 2, "the colour goes on once each blip exists (the tick after it was made)");
        assert!(ops.updated.iter().all(|(_, l)| l.colour != 0));
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.updated.len(), 2, "a steady player needs no restyle");

        let bob_blip = blips[&2].blip;
        players.remove(&2);
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.removed, vec![bob_blip], "the left peer's blip is removed");
        assert!(!blips.contains_key(&2));
        assert_eq!(blips.len(), 1);

        let ann_blip = blips[&1].blip;
        sync(&mut ops, &mut blips, &players, false);
        assert_eq!(ops.removed, vec![bob_blip, ann_blip], "leaving the world removes the last blip");
        assert!(blips.is_empty());
    }

    #[test]
    fn car_and_downed_icons_change_without_adding_a_second_blip() {
        let mut r = remote([10, 1], 100);
        r.car = Puppet::Live([20, 1]);
        r.last = Some(state(100, 4, 0));
        let mut players = BTreeMap::new();
        players.insert(3, r);
        let mut blips = BTreeMap::new();
        let mut ops = FakeBlips::new();

        sync(&mut ops, &mut blips, &players, true);
        let handle = blips[&3].blip;
        assert_eq!(ops.added[0].1, player_blip_look(3, Some(100), true), "the driver's marker is on the car");
        assert_eq!(ops.added[0].1.sprite, BLIP_CAR);

        players.get_mut(&3).unwrap().last = Some(state(0, 4, 0));
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.updated, vec![(handle, player_blip_look(3, Some(0), true))], "down updates the same blip");
        assert_eq!(ops.updated[0].1.sprite, BLIP_PLAYER_DOWNED);
        assert_eq!(ops.added.len(), 1);

        players.get_mut(&3).unwrap().last = Some(state(100, 0, 0));
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.added.len(), 2, "getting out moves the blip to the ped");
        assert_eq!(ops.added[1].0, [10, 1]);
        assert_eq!(ops.added[1].1.sprite, BLIP_NPC);
        assert_eq!(ops.removed, vec![handle]);
    }

    #[test]
    fn a_failed_icon_update_is_retried() {
        let mut players = BTreeMap::new();
        players.insert(1, remote([10, 1], 100));
        let mut blips = BTreeMap::new();
        let mut ops = FakeBlips::new();

        sync(&mut ops, &mut blips, &players, true);
        let walking = blips[&1].look;
        players.get_mut(&1).unwrap().last = Some(state(0, 0, 0));
        ops.fail_update = true;
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.updated.len(), 1, "the downed icon was tried");
        assert_eq!(blips[&1].look, walking, "a failed update is not cached as applied");

        ops.fail_update = false;
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.updated.len(), 2, "the icon is tried again on the next tick");
        assert_eq!(blips[&1].look, player_blip_look(1, Some(0), false));
        assert_eq!(ops.added.len(), 1, "no duplicate marker");
    }

    #[test]
    fn a_failed_removal_is_retried_without_a_duplicate_blip() {
        let mut r = remote([10, 1], 100);
        r.car = Puppet::Live([20, 1]);
        r.last = Some(state(100, 4, 0));
        let mut players = BTreeMap::new();
        players.insert(2, r);
        let mut blips = BTreeMap::new();
        let mut ops = FakeBlips::new();

        sync(&mut ops, &mut blips, &players, true);
        let car_blip = blips[&2].blip;
        players.get_mut(&2).unwrap().last = Some(state(100, 0, 0));
        ops.fail_remove = true;
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.removed, vec![car_blip], "the old marker's removal was tried");
        assert_eq!(ops.added.len(), 1, "a failed removal must not leave a duplicate");
        assert_eq!(blips[&2].entity, [20, 1], "the old marker is kept for the retry");

        ops.fail_remove = false;
        sync(&mut ops, &mut blips, &players, true);
        assert_eq!(ops.added.len(), 2, "the retried removal lets the ped marker in");
        assert_eq!(blips[&2].entity, [10, 1]);
        assert_eq!(ops.removed, vec![car_blip, car_blip]);
    }

    #[test]
    fn a_blip_the_game_removed_is_added_again() {
        let mut players = BTreeMap::new();
        players.insert(1, remote([10, 1], 100));
        let mut blips = BTreeMap::new();
        let mut ops = FakeBlips::new();

        sync(&mut ops, &mut blips, &players, true);
        let first = blips[&1].blip;
        ops.existing.insert(first, false);
        sync_player_blips(&mut ops, &mut blips, &players, true, true);

        assert_eq!(ops.checks, 1);
        assert_eq!(ops.added.len(), 2, "the missing blip is made again");
        assert_ne!(blips[&1].blip, first);
        assert!(ops.removed.is_empty(), "a blip already gone is not removed again");
    }

    #[test]
    fn player_blips_follow_the_active_puppet_with_a_fallback() {
        let ped = Puppet::Live([1, 2]);
        let car = Puppet::Live([3, 4]);
        assert_eq!(player_blip_entity(ped, car, false), Some([1, 2]));
        assert_eq!(player_blip_entity(ped, car, true), Some([3, 4]));
        assert_eq!(player_blip_entity(ped, Puppet::None, true), Some([1, 2]), "a missing car does not hide the player");
        assert_eq!(player_blip_entity(Puppet::None, car, false), Some([3, 4]), "a missing ped does not hide the car");
        assert_eq!(player_blip_entity(Puppet::Failed(Instant::now()), car, false), Some([3, 4]));
    }

    #[test]
    fn add_args_use_the_friendly_style_on_the_radar_and_pause_map() {
        assert_eq!(player_blip_add_args([7, 8]), [BLIP_STYLE_FRIENDLY, 7, 8, BLIP_ANCHOR, 0, 0, 0, 1]);
        assert_eq!(u64::from(joaat("blip_style_friendly")), BLIP_STYLE_FRIENDLY);
        assert_eq!(u64::from(joaat("blip_npc")), BLIP_NPC);
        assert_eq!(u64::from(joaat("blip_car")), BLIP_CAR);
        assert_eq!(u64::from(joaat("blip_player_downed")), BLIP_PLAYER_DOWNED);
        assert_eq!(PLAYER_BLIP_COLOURS, [0x33B8_815A, 0x3223_79F4, 0xA232_9CFC, 0xF85D_CD5A, 0xFC1D_56E5, 0x2E49_F70C, 0x3A1F_13CD, 0xA146_C369], "measured VI colour keys");
        assert_eq!(PLAYER_BLIP_COLOURS.len(), 8);
        assert!(PLAYER_BLIP_COLOURS.iter().all(|c| *c >= 0x1_0000), "every colour is a game modifier key");
        assert_eq!(PLAYER_BLIP_COLOURS.iter().copied().collect::<BTreeSet<_>>().len(), 8, "no two players share a colour");
    }
}

fn ensure_player_cars_visible(h: &Host, players: &BTreeMap<u8, Remote>, now: Instant) {
    {
        let mut last = PLAYER_CAR_VISIBILITY_CHECK.lock().unwrap_or_else(|p| p.into_inner());
        if last.is_some_and(|at| now.duration_since(at) < ALIVE_EVERY) {
            return;
        }
        *last = Some(now);
    }
    for r in players.values() {
        let Puppet::Live(car) = r.car else { continue };
        match h.native(IS_ENTITY_VISIBLE, &car) {
            Ok(result) if result[0] & 0xff == 0 => {
                if h.native(SET_ENTITY_VISIBLE, &[car[0], car[1], 1]).is_err()
                    && !PLAYER_CAR_VISIBILITY_ERROR_REPORTED.swap(true, Ordering::Relaxed)
                {
                    h.log("error: could not make a multiplayer player vehicle visible");
                }
            }
            Ok(_) => {}
            Err(_) if !PLAYER_CAR_VISIBILITY_ERROR_REPORTED.swap(true, Ordering::Relaxed) => {
                h.log("error: could not check multiplayer player vehicle visibility");
            }
            Err(_) => {}
        }
    }
}

trait BlipNatives {
    fn add_blip(&mut self, entity: [u64; 2], look: BlipLook) -> Option<u64>;
    fn update_blip(&mut self, blip: u64, look: BlipLook) -> bool;
    fn blip_exists(&mut self, blip: u64) -> bool;
    fn remove_blip(&mut self, blip: u64) -> bool;
}

fn player_blip_add_args(entity: [u64; 2]) -> [u64; 8] {
    let at = v3([0.0; 3]);
    [BLIP_STYLE_FRIENDLY, entity[0], entity[1], BLIP_ANCHOR, 0, at[0], at[1], 1]
}

struct GameBlips<'a>(&'a Host);

impl BlipNatives for GameBlips<'_> {
    fn add_blip(&mut self, entity: [u64; 2], look: BlipLook) -> Option<u64> {
        let blip = match self.0.native(BLIP_ADD_FOR_ENTITY, &player_blip_add_args(entity)) {
            Ok(r) if r[0] & 0xffff_ffff != 0 => r[0] & 0xffff_ffff,
            _ => {
                if !PLAYER_BLIP_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
                    self.0.log("error: could not add a multiplayer player-map blip");
                }
                return None;
            }
        };
        // the icon now; the colour on the next sync, once the blip exists (a colour modifier
        // added in the same frame as the blip left it invisible, seen in game)
        if self.0.native(SET_BLIP_SPRITE, &[blip, look.sprite, 0]).is_err() {
            let _ = self.remove_blip(blip);
            return None;
        }
        let _ = self.0.native(SET_BLIP_SCALE, &[blip, f(PLAYER_BLIP_SCALE)]);
        Some(blip)
    }

    fn update_blip(&mut self, blip: u64, look: BlipLook) -> bool {
        let sprite = self.0.native(SET_BLIP_SPRITE, &[blip, look.sprite, 0]).is_ok();
        // the colour is a blip modifier; modifiers stack and the last one added shows, so the
        // player's colour is added again after every icon change
        let colour = self.0.native(BLIP_ADD_MODIFIER, &[blip, look.colour]).is_ok();
        let ok = sprite && colour;
        if !ok && !PLAYER_BLIP_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
            self.0.log("error: could not set a multiplayer player-map blip's icon or colour");
        }
        ok
    }

    fn blip_exists(&mut self, blip: u64) -> bool {
        // DOES_BLIP_EXIST answers first for a blip this script made, even at the world origin and
        // before its first map update. It can say no for another script's blip, and the tick can
        // run under more than one, so a live coordinate also counts.
        match self.0.native(DOES_BLIP_EXIST, &[blip]) {
            Ok(r) if r[0] & 0xff != 0 => return true,
            Ok(_) => {}
            Err(_) => return true, // no answer: keep the known handle rather than add a duplicate
        }
        match self.0.native(GET_BLIP_COORDS, &[blip]) {
            Ok(r) => to_v3(&r).iter().any(|v| *v != 0.0),
            Err(_) => true, // no answer: keep the known handle rather than add a duplicate
        }
    }

    fn remove_blip(&mut self, mut blip: u64) -> bool {
        match self.0.native(REMOVE_BLIP, &[&mut blip as *mut u64 as u64]) {
            Ok(_) if blip == 0 => true,
            Ok(_) => false,
            Err(_) => {
                if !PLAYER_BLIP_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
                    self.0.log("error: could not remove a multiplayer player-map blip");
                }
                false
            }
        }
    }
}

/// Keep one friendly map blip per remote player, attached to their car while driving. The colour
/// matches their name tag, and the icon shows whether they walk, drive or are down.
/// The blip and native state are arguments so tests can drive join/leave without a game.
fn sync_player_blips(ops: &mut impl BlipNatives, blips: &mut BTreeMap<u8, PlayerBlip>, players: &BTreeMap<u8, Remote>, active: bool, check: bool) {
    let wanted: BTreeMap<u8, ([u64; 2], BlipLook)> = if active {
        players
            .iter()
            .filter_map(|(&slot, r)| {
                let (health, driving) = r.last.map_or((None, false), |p| (Some(p.health), p.vehicle != 0 && p.ride == 0));
                player_blip_entity(r.puppet, r.car, driving).map(|e| (slot, (e, player_blip_look(slot, health, driving))))
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let stale: Vec<(u8, u64)> = blips
        .iter()
        .filter_map(|(&slot, b)| wanted.get(&slot).is_none_or(|(entity, _)| *entity != b.entity).then_some((slot, b.blip)))
        .collect();
    for (slot, blip) in stale {
        // A removal can belong to another game script; ask again next tick. If the blip is already
        // gone, the entry is dropped now instead of leaking it.
        if ops.remove_blip(blip) || !ops.blip_exists(blip) {
            blips.remove(&slot);
        }
    }
    for (slot, (entity, look)) in wanted {
        if let Some(old) = blips.get(&slot).copied() {
            if old.entity != entity {
                continue; // its removal failed; do not add a duplicate
            }
            if check && !ops.blip_exists(old.blip) {
                blips.remove(&slot);
            } else {
                if old.look != look && ops.update_blip(old.blip, look) {
                    if let Some(b) = blips.get_mut(&slot) {
                        b.look = look;
                    }
                }
                continue;
            }
        }
        if let Some(blip) = ops.add_blip(entity, look) {
            // no colour yet: the next sync gives it (see GameBlips::add_blip)
            blips.insert(slot, PlayerBlip { blip, entity, look: BlipLook { colour: 0, ..look } });
        }
    }
}

/// Keep one friendly map blip per remote player, attached to their car while driving.
/// Called only from the game's script-thread tick.
fn update_player_blips(h: &Host, players: &BTreeMap<u8, Remote>, active: bool) {
    let check = if active {
        let mut last = PLAYER_BLIP_CHECK.lock().unwrap_or_else(|p| p.into_inner());
        let check = last.is_none_or(|at| Instant::now().duration_since(at) >= PLAYER_BLIP_CHECK_EVERY);
        if check {
            *last = Some(Instant::now());
        }
        check
    } else {
        *PLAYER_BLIP_CHECK.lock().unwrap_or_else(|p| p.into_inner()) = None;
        false
    };
    let mut blips = PLAYER_BLIPS.lock().unwrap_or_else(|p| p.into_inner());
    sync_player_blips(&mut GameBlips(h), &mut blips, players, active, check);
}

/// Per frame on the script thread.
pub fn tick(h: &Host) {
    let now = Instant::now();
    host_pause_frame(h, now);
    // the host's world has no people or traffic of our own. These are this-frame natives: on
    // every frame, before the throttle below (a skipped frame would let the game spawn its own)
    if JOINED.load(Ordering::Relaxed) {
        for id in PED_DENSITY.iter().chain(&TRAFFIC_DENSITY) {
            let _ = h.native(*id, &[f(0.0)]);
        }
    }
    // the host calls ticks once per frame of every script thread (well over the frame rate):
    // about 100 a second is plenty for smooth puppets
    {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let mut l = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if l.is_some_and(|t| now.duration_since(t) < TICK_EVERY) {
            return;
        }
        *l = Some(now);
    }
    let n = |id: u64, a: &[u64]| h.native(id, a).ok();
    let Some(me) = n(PLAYER_PED_ID, &[]).map(|r| [r[0], r[1]]).filter(|m| m[0] != 0) else { return };
    let pos = n(GET_ENTITY_COORDS, &[me[0], me[1], 0]).map(|r| to_v3(&r));
    let heading = n(GET_ENTITY_HEADING, &me).map_or(0.0, |r| f32::from_bits(r[0] as u32));
    let vel = n(GET_ENTITY_VELOCITY, &[me[0], me[1], 0]).map_or([0.0; 3], |r| to_v3(&r));
    let health_read = n(GET_ENTITY_HEALTH, &me).map(|r| r[0] as u32);
    let mut health_known = health_read.is_some();
    let mut health = health_read.map_or(0, |hp| hp.min(u32::from(u16::MAX))) as u16;
    let weapon = n(GET_SELECTED_PED_WEAPON, &me).map_or(0, |r| r[0] as u32);
    let model = n(GET_ENTITY_MODEL, &me).map_or(0, |r| r[0]);
    // in a vehicle: its place and speed, and its model for the others' vehicle puppet
    let veh = n(GET_VEHICLE_PED_IS_USING, &[me[0], me[1], 0]).map(|r| [r[0], r[1]]).filter(|v| v[0] != 0);
    let (pos, heading, vel, veh_model) = match veh {
        Some(v) => (
            n(GET_ENTITY_COORDS, &[v[0], v[1], 0]).map(|r| to_v3(&r)).or(pos),
            n(GET_ENTITY_HEADING, &v).map_or(heading, |r| f32::from_bits(r[0] as u32)),
            n(GET_ENTITY_VELOCITY, &[v[0], v[1], 0]).map_or(vel, |r| to_v3(&r)),
            n(GET_ENTITY_MODEL, &v).map_or(0, |r| r[0]),
        ),
        None => (pos, heading, vel, 0),
    };

    let mut g = SHARED.lock().unwrap_or_else(|p| p.into_inner());
    let s = g.get_or_insert_with(Shared::default);
    let snapped = apply_snap_requests(s);
    if snapped > 0 {
        s.pause_snaps += 1;
        h.log(&format!("Altify MP: snapped {snapped} remote player{} to where they are now after a pause", if snapped == 1 { "" } else { "s" }));
    }
    if s.own_model_key == 0 {
        s.own_model_key = model;
    }
    s.own_ped = me;
    if s.pending_hurt > 0 {
        // what others did to our puppet in their worlds lands on us here
        let hurt = std::mem::take(&mut s.pending_hurt);
        let hp = n(GET_ENTITY_HEALTH, &me).map_or(0, |r| r[0] as u32);
        if hp > 0 {
            let (remaining, respawn) = damage_respawn(hp, hurt, now);
            if n(SET_ENTITY_HEALTH, &[me[0], me[1], u64::from(remaining), 0, 0, 0, 0]).is_some() {
                health = remaining.min(u32::from(u16::MAX)) as u16;
                health_known = true;
                if let Some(respawn) = respawn {
                    s.local_respawn = Some(respawn);
                    h.log(&format!("Altify MP: fatal multiplayer hit; reviving in {} s if the game has not respawned us by then", LOCAL_RESPAWN_DELAY.as_secs()));
                }
            } else {
                h.log("Altify MP: could not apply multiplayer damage; the health native is unavailable");
            }
        }
    }
    let (respawn, step) = if s.role.is_some() {
        local_respawn_step(s.local_respawn, now, health_known.then_some(u32::from(health)))
    } else {
        (None, LocalRespawnStep::Wait)
    };
    s.local_respawn = respawn;
    match step {
        LocalRespawnStep::Revive(attempt) => {
            let max_health = n(GET_PED_MAX_HEALTH, &me).and_then(|r| ped_max_health(r[0]));
            let revived = max_health.filter(|hp| {
                n(SET_ENTITY_HEALTH, &[me[0], me[1], u64::from(*hp), 0, 0, 1, 1]).is_some()
            });
            if revived.is_some() {
                h.log(&format!("Altify MP: automatic respawn attempt {attempt} sent; awaiting health update"));
            } else {
                h.log(&format!("Altify MP: automatic respawn attempt {attempt} could not call the revive native; will retry"));
            }
        }
        LocalRespawnStep::GiveUp => {
            h.log(&format!("Altify MP: automatic respawn failed after {LOCAL_RESPAWN_MAX_ATTEMPTS} attempts; check the game log or respawn manually"));
        }
        LocalRespawnStep::Wait | LocalRespawnStep::Clear => {}
    }
    s.own_vehicle = veh.unwrap_or_default();
    s.in_vehicle = veh.is_some();
    if let Some(pos) = pos.filter(|p| p.iter().all(|c| c.is_finite())) {
        let speed = (vel[0] * vel[0] + vel[1] * vel[1]).sqrt();
        let mv = if s.in_vehicle { Move::InVehicle } else { Move::from_speed(speed) };
        let anim = s.own.map_or(0, |o| o.anim);
        let vel = if vel.iter().all(|c| c.is_finite() && c.abs() < 400.0) { vel } else { [0.0; 3] };
        // the outfit is read about once a second (it changes rarely)
        let outfit = match s.own {
            Some(o) if s.outfit_read.is_some_and(|t| now.duration_since(t).as_millis() < 1000) => o.outfit,
            _ => {
                s.outfit_read = Some(now);
                n(GET_EQUIPPED_OUTFIT_FOR_PED, &me).map_or(0, |r| r[0] as u32)
            }
        };
        // riding in a car the others have too (a shared or streamed one): which, and the seat
        let (ride, seat) = match veh {
            Some(v) => {
                let seat = (-1i64..=6).find(|&k| n(GET_PED_IN_VEHICLE_SEAT, &[v[0], v[1], k as u64]).is_some_and(|r| [r[0], r[1]] == me)).unwrap_or(-1) as i8;
                let id = match s.role {
                    Some(Role::Host) => s.veh_handles.iter().find(|(_, h)| **h == v).map(|(id, _)| *id),
                    Some(Role::Joiner) => s.mirrors.iter().find(|(k, m)| k.0 && m.puppet == Puppet::Live(v)).map(|(k, _)| k.1),
                    None => None,
                };
                (id.map_or(0, |i| i + 1), seat)
            }
            None => (0, -1),
        };
        // shots: counted here on every tick, so one fired between two states still reaches the
        // others (a held trigger counts on at SHOT_EVERY)
        let shooting = veh.is_none() && weapon != 0 && n(IS_PED_SHOOTING, &me).is_some_and(|r| r[0] & 0xff != 0);
        if shooting && (!s.was_shooting || s.shot_at.is_none_or(|at| now.duration_since(at) >= SHOT_EVERY)) {
            s.shots = s.shots.wrapping_add(1);
            s.shot_at = Some(now);
        }
        s.was_shooting = shooting;
        let fired_lately = s.shot_at.is_some_and(|at| now.duration_since(at) < FIRE_POSE);
        // aiming (and firing): at where the camera looks, AIM_REACH out. A shot from the hip
        // counts as aiming for a moment, so the puppet raises its weapon for it.
        let aiming = veh.is_none() && weapon != 0 && (fired_lately || n(IS_PED_AIMING, &me).is_some_and(|r| r[0] & 0xff != 0));
        let (aim, aim_at) = if aiming {
            let firing = shooting || fired_lately;
            let at = match (n(GET_GAMEPLAY_CAM_COORD, &[]).map(|r| to_v3(&r)), n(GET_GAMEPLAY_CAM_ROT, &[2]).map(|r| to_v3(&r))) {
                (Some(c), Some(r)) => aim_point(c, r),
                _ => pos,
            };
            (if firing { 2 } else { 1 }, at)
        } else {
            (0, [0.0; 3])
        };
        let aim_at = if aim_at.iter().all(|c| c.is_finite() && c.abs() < 1.0e5) { aim_at } else { [0.0; 3] };
        // off the ground on foot (a jump, a fall, a climb, flying): the others carry our puppet at
        // our height then; otherwise it stands on the ground of their world
        // the game says "not in the air" for a player the trainer holds up (flight: seen live 24 m
        // up), so the ground of our own world under the feet counts too
        let native_air = n(IS_ENTITY_IN_AIR, &me).is_some_and(|r| r[0] & 0xff != 0);
        let over = h.ground_z(pos[0], pos[1], pos[2]).map(|g| pos[2] - g);
        let air = veh.is_none() && off_ground(native_air, over);
        s.own_air = (air, native_air, over);
        if SNAP_LOG.load(Ordering::Relaxed) && OWN_AIR.swap(air, Ordering::Relaxed) != air {
            h.log(&format!("own state: in the air {air} (the game says {native_air}, {over:.1?} m over the ground)"));
        }
        s.own = Some(PlayerState { pos, heading: heading.rem_euclid(360.0), vel, mv, air, anim, health, weapon, vehicle: veh_model, outfit, ride, seat, aim, aim_at, shots: s.shots, t: clock_ms(now) });
        car_share_tick(h, s, now);
    }
    // /skin by name: the probe ped's model key
    if let Some((probe, _, key @ None)) = s.model_probe.as_mut() {
        *key = n(GET_ENTITY_MODEL, probe).map(|r| r[0]).filter(|&k| k != 0);
    }
    cam_tick(h, s);
    if let Some(slot) = s.test_boom.take() {
        let car = if slot == 0 { Some(s.own_vehicle).filter(|v| v[0] != 0) } else if let Some(Puppet::Live(c)) = s.players.get(&slot).map(|r| r.car) { Some(c) } else { None };
        // EXPLODE_VEHICLE is not a native of this game (round 19): an explosion at the car
        let res = car.and_then(|c| n(GET_ENTITY_COORDS, &[c[0], c[1], 0])).map(|r| {
            let at = crate::ws_api::v3(to_v3(&r));
            n(ADD_EXPLOSION, &[at[0], at[1], 7, f(2.0), 1, 0, f(1.0)]).is_some()
        });
        // a moving car outruns its explosion (seen live): it is wrecked by hand as well
        if let Some(c) = car {
            n(SET_ENTITY_HEALTH, &[c[0], c[1], 0, 0, 0, 0, 0]);
        }
        h.log(&format!("mpboom #{slot}: car {car:?}, exploded {res:?}"));
    }
    if let Some((slot, amount)) = s.test_hurt.take()
        && let Some(Puppet::Live(e)) = s.players.get(&slot).map(|r| r.puppet)
    {
        let hp = n(GET_ENTITY_HEALTH, &e).map_or(0, |r| r[0] as u32);
        n(SET_ENTITY_HEALTH, &[e[0], e[1], u64::from(hp.saturating_sub(amount).max(1)), 0, 0, 0, 0]);
    }
    let Some(role) = s.role else {
        update_player_blips(h, &s.players, false);
        // out of a world: our own weather and clock again, as they were when we joined
        if std::mem::take(&mut s.weather_held) {
            n(SET_WEATHER_TYPE_FROZEN, &[0]);
        }
        if let Some((hh, mm, w)) = s.world_saved.take() {
            n(SET_CLOCK_TIME, &[u64::from(hh), u64::from(mm), 0, 0]);
            if w != 0 {
                n(SET_WEATHER_TYPE, &[u64::from(w), 1, 1, 0, f(0.0), 0, 1]);
            }
        }
        return;
    };
    let t = secs(epoch(), now);
    let exists = |e: [u64; 2]| h.native(DOES_ENTITY_EXIST, &e).is_ok_and(|r| r[0] & 0xff != 0);
    // a puppet the game took away (its own cleanup, a script, a crash of the car): forgotten here
    // and by the trainer, and made again by the worker. No native ever gets a dead handle.
    let mut lost: Vec<[u64; 2]> = Vec::new();
    for r in s.players.values_mut() {
        if let Puppet::Live(e) = r.puppet
            && !exists(e)
        {
            lost.push(e);
            r.puppet = Puppet::Failed(now);
        }
        // a car destroyed in our world (shot, blown up) is a wreck its player is not driving: it
        // goes, and a fresh copy is made like for a car the game took away
        if let Puppet::Live(c) = r.car
            && (!exists(c) || h.native(GET_ENTITY_HEALTH, &c).is_ok_and(|x| x[0] as u32 == 0))
        {
            lost.push(c);
            r.car = Puppet::Failed(now);
            // asked for again by the worker
            r.car_model = 0;
        }
    }
    for m in s.mirrors.values_mut() {
        if let Puppet::Live(e) = m.puppet
            && m.checked.is_none_or(|at| now.duration_since(at) >= ALIVE_EVERY)
        {
            m.checked = Some(now);
            if !exists(e) {
                lost.push(e);
                m.puppet = Puppet::Failed(now);
                m.seated = false;
                m.painted = false;
            }
        }
    }
    // A host copy of a peer's car the game destroyed: the owner is told, and the mirror drops it
    // for everyone else. The handle is already gone; it is not queued for deletion.
    let peer_gone: Vec<((u8, u16), [u64; 2])> = s.carpool.peers.iter().filter(|(_, v)| !exists(**v)).map(|(k, v)| (*k, *v)).collect();
    for (key, car) in peer_gone {
        s.carpool.peers.remove(&key);
        s.carpool.owners.remove(&car);
        s.shared_cars.retain(|v| *v != car);
        s.carpool.gone.push(key);
    }
    s.lost += lost.len() as u32;
    s.to_delete.append(&mut lost);

    // puppets of remote players, and their name tags
    for (slot, r) in s.players.iter_mut() {
        let snap = begin_snap(r);
        // A snap goes to the newest sample, not the delay-buffered one we normally follow.
        let Some(p) = (if snap { r.track.newest().map(|(_, p)| p) } else { r.track.at(t) }) else { continue };
        let riding = r.last.is_some_and(|l| l.ride != 0);
        let driving = r.last.is_some_and(|l| l.vehicle != 0) && !riding;
        if let (Puppet::Live(c), true) = (r.car, driving) {
            let before = r.car_smooth.snaps;
            let sp = r.car_smooth.step(t, p, CAR_SNAP);
            let snapped = r.car_smooth.snaps != before;
            r.walk.snaps += r.car_smooth.snaps - before;
            if let Some((then, was)) = r.car_at.filter(|_| !snapped) {
                let dt = (t - then) as f32;
                let off = (0..3).map(|i| (sp.pos[i] - was[i] - p.vel[i] * dt).powi(2)).sum::<f32>().sqrt();
                r.car_lurch = r.car_lurch.max(off);
            }
            r.car_at = Some((t, sp.pos));
            // the test camera and the name tag follow the car
            r.walk.at = sp.pos;
            h.place_entity(c, sp.pos, sp.heading, Some(sp.vel));
        }
        if let Puppet::Live(e) = r.puppet {
            if riding {
                // seated in our copy of the car they ride (the worker seats them); the car moves them
            } else if driving {
                // while driving the person waits out of sight under the car
                h.place_entity(e, [p.pos[0], p.pos[1], p.pos[2] - 40.0], p.heading, Some([0.0; 3]));
                r.walk = Walk { at: r.walk.at, snaps: r.walk.snaps, lifts: r.walk.lifts, paced_by: r.walk.paced_by, ..Walk::default() };
            } else if r.last.is_some_and(|l| l.health == 0) {
                // the player is dead in their world: our puppet lies down (the worker plays the
                // trainer's play_dead action on it; health 0 set from here would not take)
                if !r.dead {
                    r.dead = true;
                    r.anim = DEAD_ACTION.into();
                }
            } else if r.dead {
                // back from the dead: up again
                r.dead = false;
                r.anim.clear();
                r.walk.revived = Some(now);
            } else if r.leaving.is_some_and(|at| now.duration_since(at) < LEAVE_FOR) {
                // getting out of a car: the game's leave task runs, not ours
            } else {
                r.leaving = None;
                // back from the dead: it gets up only once the worker has given the game the stop
                // of the dead pose (one action per step, and several may wait); the grace runs from then
                if r.walk.revived.is_some() && r.anim != r.anim_applied {
                    r.walk.revived = Some(now);
                }
                // the shots first: the aim below is not given again under a shot that waits
                count_shots(r, now);
                aim_puppet(h, e, r, now);
                shoot_puppet(h, e, r, now);
                if r.aim_applied.is_some() {
                    r.seen_shooting += u32::from(n(IS_PED_SHOOTING, &e).is_some_and(|x| x[0] & 0xff != 0));
                    let at = crate::ws_api::v3(r.walk.at);
                    r.seen_bullets += u32::from(n(IS_BULLET_IN_AREA, &[at[0], at[1], f(12.0), 0]).is_some_and(|x| x[0] & 0xff != 0));
                }
                let first = !r.walk.settled;
                match steer(h, e, &r.track, t, &mut r.walk, now, r.last.is_some_and(|l| l.air), r.aim_applied.is_some(), armed_rule()) {
                    OK => s.placed.0 += 1,
                    err => s.placed.1 = err,
                }
                if first {
                    // shootable: hits are passed on to the player, then healed
                    n(SET_ENTITY_INVINCIBLE, &[e[0], e[1], 0]);
                }
                let hp = n(GET_ENTITY_HEALTH, &e).map_or(0, |r| r[0] as u32);
                let base = *r.health_base.get_or_insert(hp);
                if hp > 0 && hp < base {
                    s.hits_out.push((*slot, (base - hp).min(u32::from(crate::proto::MAX_HIT)) as u16));
                    n(SET_ENTITY_HEALTH, &[e[0], e[1], u64::from(base), 0, 0, 0, 0]);
                } else if hp == 0 && base > 0 && !r.killed {
                    // a killing blow in our world: all of it, once, and a fresh puppet
                    r.killed = true;
                    s.hits_out.push((*slot, base.min(u32::from(crate::proto::MAX_HIT)) as u16));
                    r.puppet_model.clear();
                }
            }
        }
        if snap && !riding && !driving && !r.dead && let Puppet::Live(e) = r.puppet {
            // a pause can leave the interpolation far behind: put the puppet on the newest state
            h.place_entity(e, p.pos, p.heading, Some(p.vel));
            let (snaps, lifts, paced_by) = (r.walk.snaps, r.walk.lifts, r.walk.paced_by);
            r.walk = Walk { at: p.pos, snaps, lifts, paced_by, ..Walk::default() };
        }
        // the tag over the puppet where it really is (it walks a little behind or ahead of the target)
        let base = if r.walk.at != [0.0; 3] { r.walk.at } else { p.pos };
        let head = crate::ws_api::v3([base[0], base[1], base[2] + 1.0]);
        let (mut x, mut y) = (0f32, 0f32);
        let ok = n(GET_SCREEN_COORD_FROM_WORLD_COORD, &[head[0], head[1], &mut x as *mut f32 as u64, &mut y as *mut f32 as u64]).is_some_and(|r| r[0] & 0xff != 0);
        r.screen = (ok && x.is_finite() && y.is_finite()).then_some((x, y));
    }
    update_player_blips(h, &s.players, true);
    ensure_player_cars_visible(h, &s.players, now);

    match role {
        Role::Joiner => {
            for m in s.mirrors.values_mut() {
                let Puppet::Live(e) = m.puppet else { continue };
                if m.vehicle {
                    if let Some(p) = m.track.at(t) {
                        let sp = m.smooth.step(t, p, CAR_SNAP);
                        // standing still, with or without a driver (traffic the host's game holds in the air where its
                        // ground is not loaded has a driver too); one that moves follows the host
                        let parked = sp.vel[0].hypot(sp.vel[1]).hypot(sp.vel[2]) < PARKED_SPEED;
                        let (settle, mut z) = m.ground.plan(parked, sp.pos[2], now);
                        // moving: on our ground at the ride height learnt for its model when one of
                        // them stood still (the host's game moves far traffic without physics, and
                        // its height there can be off by metres)
                        if !parked && let Some(&ride) = s.car_ride.get(&m.model) {
                            let ground = h.ground_z(sp.pos[0], sp.pos[1], sp.pos[2] + 3.0);
                            z = moving_car_z(sp.pos[2], ground, ride);
                        }
                        h.place_entity(e, [sp.pos[0], sp.pos[1], z], sp.heading, Some(sp.vel));
                        if settle {
                            // the game sets it down on our ground; how far it went is kept, and
                            // its height over the ground is the ride height of its model
                            n(SET_VEHICLE_ON_GROUND_PROPERLY, &[e[0], e[1], 0, 0, 0]);
                            let got = n(GET_ENTITY_COORDS, &[e[0], e[1], 0]).map(|r| to_v3(&r)[2]);
                            m.ground.settled(sp.pos[2], got, now);
                            if m.ground.dz.abs() > 0.5 {
                                GROUND_FIXES.fetch_add(1, Ordering::Relaxed);
                            }
                            if let Some(gz) = got
                                && let Some(ride) = h.ground_z(sp.pos[0], sp.pos[1], gz + 1.5).map(|g| gz - g).filter(|r| (0.0..=3.0).contains(r))
                            {
                                s.car_ride.insert(m.model, ride);
                            }
                        }
                    }
                } else if !m.seated {
                    // the people of the host's world walk on ground
                    steer(h, e, &m.track, t, &mut m.walk, now, false, false, 0);
                }
            }
            if let Some((hh, mm, ss, w)) = s.world
                && s.world_applied != Some((hh, w))
            {
                if s.world_saved.is_none() {
                    // ours, for when we leave
                    let own_h = n(GET_CLOCK_HOURS, &[]).map_or(12, |r| r[0] as u8 % 24);
                    let own_m = n(GET_CLOCK_MINUTES, &[]).map_or(0, |r| r[0] as u8 % 60);
                    let own_w = n(GET_PREV_WEATHER_TYPE_HASH, &[]).map_or(0, |r| r[0] as u32);
                    s.world_saved = Some((own_h, own_m, own_w));
                }
                n(SET_CLOCK_TIME, &[u64::from(hh), u64::from(mm), u64::from(ss), 0]);
                if w != 0 {
                    n(SET_WEATHER_TYPE, &[u64::from(w), 1, 1, 0, f(0.0), 0, 1]);
                    n(SET_WEATHER_TYPE_FROZEN, &[1]);
                    s.weather_held = true;
                }
                s.world_applied = Some((hh, w));
            }
        }
        Role::Host => host_world(h, s, now),
    }
}

/// Our aim point: AIM_REACH out from the camera at `cam` along its rotation (degrees: pitch,
/// roll, yaw).
pub fn aim_point(cam: [f32; 3], rot: [f32; 3]) -> [f32; 3] {
    let (p, y) = (rot[0].to_radians(), rot[2].to_radians());
    [cam[0] - y.sin() * p.cos() * AIM_REACH, cam[1] + y.cos() * p.cos() * AIM_REACH, cam[2] + p.sin() * AIM_REACH]
}

/// Script thread: the puppet aims (and fires) where its player does, or stops aiming.
fn aim_puppet(h: &Host, e: [u64; 2], r: &mut Remote, now: Instant) {
    // nobody aims at a run: a puppet that has to run to keep up lowers its weapon and runs (the
    // aiming walk is slow, and it would fall behind until it had to be put on the spot)
    // (behind: the weapon stays down until the gap is closed, not just under the limit again,
    // or the puppet would switch between the two walks all the time and get nowhere)
    let rule = armed_rule();
    r.catching_up = fell_behind(rule, r.catching_up, r.walk.error);
    // on the move the weapon comes up only to fire: the game's aiming walk is far slower than a
    // player's (it pauses at every new order), so a puppet that kept it up would trail its player
    let want = r.last.filter(|l| aim_wanted(rule, l, r.catching_up, r.shots_due)).map(|l| (l.aim_at, l.aim == 2));
    let firing = r.shots_due > 0 || r.shot_last.is_some_and(|at| now.duration_since(at) < FIRE_POSE);
    let again = match (want, r.aim_applied) {
        (None, None) => false,
        (None, Some(_)) | (Some(_), None) => true,
        // a walking puppet's aim is carried by its move orders: only a clear change is sent
        (Some((p, _)), Some((q, _))) => {
            let moved = (p[0] - q[0]).hypot(p[1] - q[1]).hypot(p[2] - q[2]);
            if r.walk.pace == 0 { aim_again_standing(moved, r.aim_at.map(|t| now.duration_since(t)), firing) } else { moved > AIM_MOVE_WALKING }
        }
    };
    let switched = want.is_some() != r.aim_applied.is_some();
    if again {
        h.ped_aim(e, want.map(|w| w.0), want.is_some_and(|w| w.1));
        r.aim_since = match (want, r.aim_applied) {
            (Some(_), Some(_)) => r.aim_since,
            (Some(_), None) => Some(now),
            (None, _) => None,
        };
        r.aim_applied = want;
        r.aim_at = Some(now);
        // raising or lowering the weapon changes the walk itself: the move order is given again
        // with it. A new aim point alone is picked up by the next move order.
        if switched {
            r.walk.tasked = None;
        }
        r.walk.idle_heading = None;
    }
}

/// Whether a puppet that fell behind while aiming keeps its weapon down: from `AIM_MAX_BEHIND` m
/// behind (`armed_rule=1`: AIM_BEHIND_RUN, it has more room and catches up faster) until it is
/// within AIM_CLOSE again, not just under the limit, or it would switch between the two walks
/// all the time and get nowhere.
fn fell_behind(rule: u8, was: bool, error: f32) -> bool {
    error > if was { AIM_CLOSE } else if rule == 0 { AIM_MAX_BEHIND } else { AIM_BEHIND_RUN }
}

/// Whether a puppet has its weapon up, from its player's last state.
///
/// Rule 0 (round 13): never at a run (over AIM_MAX_SPEED) or while catching up; on the move only
/// to fire. A player who fired at a run had a puppet that never fired, and a walking one that
/// fired trailed (the aiming walk is slow) until it was put on the spot.
///
/// Rule 1, run and raise: the weapon never decides how a puppet travels. Standing, it is up
/// whenever the player aims. On the move it comes up only for a burst (the player fires, or shots
/// are still owed), at any speed, and goes down again as the burst ends; the puppet then closes
/// the gap at a matched speed (`chase`) with AIM_ROOM to do it in. Only a puppet that has fallen
/// AIM_BEHIND_RUN behind lowers its weapon in the middle of a burst.
fn aim_wanted(rule: u8, l: &PlayerState, catching_up: bool, shots_due: u8) -> bool {
    let speed = l.vel[0].hypot(l.vel[1]);
    let moving = speed > AIM_STAND_SPEED;
    if l.aim == 0 || l.weapon == 0 || catching_up {
        return false;
    }
    if rule == 0 { speed <= AIM_MAX_SPEED && (!moving || l.aim == 2) } else { !moving || l.aim == 2 || shots_due > 0 }
}

/// Whether a standing puppet's aim is given again: its point moved `moved` m since the aim was
/// last given, `since` ago. The firing flag alone is no reason (the aiming task ignores it, and
/// it flips at the start and the end of every burst), and while shots wait the aim is left alone
/// unless it is far off: a fresh aiming task swallowed the shots given right after it.
fn aim_again_standing(moved: f32, since: Option<Duration>, firing: bool) -> bool {
    let (far, old) = if firing { (AIM_MOVE_FIRING, AIM_AGAIN_FIRING) } else { (AIM_MOVE, AIM_AGAIN) };
    moved > far || since.is_none_or(|d| d > old)
}

/// The shots our puppet owes after its player's count went from `seen` to `now_count`: the old
/// debt plus the new shots, at most MAX_SHOTS_DUE. A jump back or a long gap is not a burst to
/// replay.
fn shots_owed(due: u8, seen: Option<u8>, now_count: u8) -> u8 {
    match seen.map(|s| now_count.wrapping_sub(s)) {
        Some(n) if n <= 40 => due.saturating_add(n).min(MAX_SHOTS_DUE),
        _ => due,
    }
}

/// Script thread: counts the shots the player fired since the last state we looked at.
fn count_shots(r: &mut Remote, now: Instant) {
    let Some(l) = r.last else { return };
    let due = shots_owed(r.shots_due, r.shots_seen, l.shots);
    if due > r.shots_due {
        r.shots_noted = Some(now);
    }
    r.shots_due = due;
    r.shots_seen = Some(l.shots);
}

/// What to do with a puppet's waiting shots this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ShotStep {
    /// Nothing to fire, the last shot was a moment ago, or the aim is not ready yet.
    Wait,
    /// Not armed or not aiming: the shots are given up, not saved up.
    Forget,
    Fire,
}

/// `since_shot`: since the last shot (or try); `aiming`: the puppet was told to aim and its
/// player is armed; `raised`, `given`: since the weapon first came up and since the aim was last
/// given. The aiming task has to be running before it can fire, after every aiming order and not
/// only the first.
/// `keep`: how long owed shots wait for a weapon that is down (`armed_rule=1`: it comes up for
/// the burst a moment after the shots arrive; rule 0: no wait).
fn shot_step(due: u8, since_shot: Option<Duration>, gap: Duration, aiming: bool, raised: Option<Duration>, given: Option<Duration>, noted: Option<Duration>, keep: Duration) -> ShotStep {
    if due == 0 || since_shot.is_some_and(|d| d < gap) {
        ShotStep::Wait
    } else if !aiming {
        if noted.is_some_and(|d| d < keep) { ShotStep::Wait } else { ShotStep::Forget }
    } else if raised.is_none_or(|d| d < AIM_SETTLE) || given.is_none_or(|d| d < AIM_SETTLE) {
        ShotStep::Wait
    } else {
        ShotStep::Fire
    }
}

/// Script thread: the puppet fires the shots its player fired (`count_shots`): the game's own
/// shot from the puppet's weapon (host API 1.9), one per shot counted, a little apart. The
/// bullets are harmless: hits are decided in the shooter's own world and travel as hit messages.
/// A puppet shoots only while it aims, so a shot waits until the aim was given a moment ago.
fn shoot_puppet(h: &Host, e: [u64; 2], r: &mut Remote, now: Instant) {
    let Some(l) = r.last else { return };
    let ago = |at: Option<Instant>| at.map(|at| now.duration_since(at));
    let aim = r.aim_applied.filter(|_| l.weapon != 0);
    let keep = if armed_rule() == 0 { Duration::ZERO } else { SHOT_WAIT };
    match shot_step(r.shots_due, ago(r.shot_last), shot_gap(), aim.is_some(), ago(r.aim_since), ago(r.aim_at), ago(r.shots_noted), keep) {
        ShotStep::Wait => {}
        ShotStep::Forget => {
            r.shots_forgot += u32::from(r.shots_due);
            r.shots_due = 0;
        }
        ShotStep::Fire => {
            r.shot_last = Some(now);
            // at where the player aims now (the aim order itself may be a little older)
            let at = if l.aim != 0 { l.aim_at } else { aim.map_or(l.aim_at, |a| a.0) };
            // a shot the trainer did not take (its few places for this puppet are full) stays
            // owed and is asked for again: it used to be counted off and lost
            if h.ped_shoot(e, at) {
                r.shots_due -= 1;
                r.shots_fired += 1;
            } else {
                r.shots_refused += 1;
            }
        }
    }
}

/// Behind by more than this (m): snap to the spot instead of walking there. Below it the pace
/// is raised a little to catch up (the soft band).
const SNAP_AT: f32 = 4.0;
/// How far behind (m) a puppet may be before it is put on the spot: SNAP_AT, or what its player
/// covers in 1.5 s when that is more. A puppet whose player breaks into a run starts a moment
/// late and catches up at a faster pace; putting it on the spot for that would be the snap.
pub fn snap_at(speed: f32) -> f32 {
    SNAP_AT.max(speed * 1.5).min(12.0)
}

const PEAK_FOR: Duration = Duration::from_secs(3);
/// A new go-to task at most this often (a fresh task restarts the stride).
const RETASK: Duration = Duration::from_millis(400);
/// Steer toward where the remote will be this far ahead (s).
const LOOKAHEAD: f32 = 1.5;
/// An aiming puppet is sent at least this far ahead (m).
const AIM_AHEAD: f32 = 8.0;

/// The pace for a ground speed (m/s): 0 idle, 1 walk, 2 run, 3 sprint; and its move blend ratio.
pub fn pace_of(speed: f32) -> (u8, f32) {
    // move blend ratio: 1 walks about 1.4 m/s, 2 runs about 4 m/s, 3 sprints about 6.5 m/s
    match speed {
        v if v < 0.3 => (0, 0.0),
        v if v < 2.5 => (1, (v / 1.4).clamp(0.6, 1.6)),
        v if v < 5.5 => (2, (1.0 + v / 4.0).clamp(1.6, 2.6)),
        _ => (3, 3.0),
    }
}

/// The move blend ratio for a ground speed (m/s), continuous: 1 walks about 1.4 m/s, 2 runs about
/// 4 m/s, 3 sprints about 6.5 m/s (the figures `pace_of` goes by).
pub fn blend_for(v: f32) -> f32 {
    match v {
        v if v <= 1.4 => (v / 1.4).max(0.6),
        v if v <= 4.0 => 1.0 + (v - 1.4) / 2.6,
        v => (2.0 + (v - 4.0) / 2.5).min(3.0),
    }
}

/// Speed matched catch up (`armed_rule=1`): the pace and blend for a puppet `err` m behind a
/// player moving at `speed` m/s. It travels at the player's speed plus what closes the gap in
/// CHASE_IN s, so a small gap is a slightly brisker walk and a large one a run, without the step
/// from "a little faster" to "sprint" at 3 m that `catch_up` has.
pub fn chase(speed: f32, err: f32) -> (u8, f32) {
    let v = (speed + (err - CHASE_FROM).max(0.0) / CHASE_IN).min(CHASE_MAX.max(speed));
    (pace_of(v).0.max(1), blend_for(v))
}

/// How far behind (m) a puppet on foot may be before it is put on the spot. `armed_rule=1`: a
/// puppet that had its weapon up lately gets at least AIM_ROOM (lowering the weapon and getting
/// back up to speed takes a moment; being a few metres behind for that moment is not seen, a
/// puppet jumping onto its spot is).
pub fn snap_room(rule: u8, peak: f32, aimed_lately: bool) -> f32 {
    let room = snap_at(peak);
    if rule != 0 && aimed_lately { room.max(AIM_ROOM) } else { room }
}

/// A puppet past its room that is closing the gap at least this fast (m/s) is left to close it;
/// only past `hard_room` is it put on the spot whatever it does. Most snaps of round 19's
/// baseline were puppets already on their way back (a run that ended, a slope, a kerb).
const CLOSING: f32 = 0.4;
/// How quickly the closing rate follows (s).
const RATE_TAU: f32 = 0.2;
/// A puppet past its room is put on the spot only when it stays past it this long without
/// closing: one that runs on past a stop or cuts a corner is back within its room by then.
const OVER_FOR: Duration = Duration::from_millis(1200);
/// After its player came back from the dead a puppet gets up first: this long it has HARD_MIN.
const REVIVE_GRACE: Duration = Duration::from_secs(4);
const HARD_MIN: f32 = 10.0;

/// The distance (m) past which a puppet on foot is put on the spot even while it closes the gap.
pub fn hard_room(room: f32) -> f32 {
    (room * 1.75).clamp(HARD_MIN, 14.0)
}

/// The pace and blend for a moving player (`speed` m/s) whose puppet is `err` m from it, `along`
/// m of that ahead (+) or behind (-) along the player's way. Behind: `chase`. Ahead (it ran on
/// past a stop or a turn): a little slower than its player until it is back beside it, never a
/// sprint away from it.
pub fn follow(speed: f32, err: f32, along: f32) -> (u8, f32) {
    if along > AHEAD_FROM {
        let v = (speed - (along - AHEAD_FROM) / CHASE_IN).max(speed * 0.5);
        (pace_of(v).0.max(1), blend_for(v))
    } else {
        chase(speed, err)
    }
}
const AHEAD_FROM: f32 = 0.8;

/// The blend with the catch-up for being `err` m behind (soft correction).
pub fn catch_up(blend: f32, err: f32) -> f32 {
    // far behind: a sprint, whatever the player's own pace
    if err > 3.0 {
        3.0
    } else if err > 0.8 {
        (blend * (1.0 + (err - 0.8) * 0.35)).min(3.0)
    } else {
        blend
    }
}

// Heights. A puppet on foot is simulated by the game: it stands on the ground of this world.
// That is the right height whenever its player stands on ground too, so the height a grounded
// player reports is never forced on its puppet (a puppet a few metres behind on a slope is lower
// or higher than its player, and both are right). Height is corrected apart from the distance
// behind, and blended over time:
// - a player in the air (a state says so) more than Z_FREE above or below its puppet: the puppet
//   is carried along the track, all three axes blended, until the player is on ground again;
// - a grounded player whose puppet stays more than Z_LEVEL off for Z_PATIENCE: it may stand on
//   another floor. Only when this world has ground at the player's height under the puppet is it
//   brought there, a part of the way per tick. With no such ground it is left where it stands.
// A pure height error is put right in one jump only past Z_HARD (under the map, a teleport).
/// A height difference up to this (m) is left alone even for a player in the air: a jump, a step.
const Z_FREE: f32 = 1.5;
const Z_LEVEL: f32 = 2.5;
const Z_PATIENCE: Duration = Duration::from_millis(1000);
/// Another floor is only looked for when the puppet is this near (m) its spot, this often.
const Z_NEAR: f32 = 2.5;
const Z_PROBE_EVERY: Duration = Duration::from_millis(500);
/// A height blend closes with this time constant (s), at most this fast (m/s), and ends this near (m).
const Z_BLEND: f32 = 0.30;
const Z_RATE: f32 = 12.0;
/// A carried puppet closes what the track's own velocity leaves at most this fast (m/s, per axis).
const CARRY_RATE: f32 = 20.0;
const Z_DONE: f32 = 0.3;
/// A height error past this (m) is a teleport: on the spot at once.
const Z_HARD: f32 = 30.0;
/// A standing ped's position is about this far (m) above the ground under it.
const PED_ORIGIN: f32 = 1.0;
/// A snapped puppet of a grounded player is stood on this world's ground when that is at most this
/// far (m) below the height its player reports, or this far above it.
const SPOT_BELOW: f32 = 6.0;
const SPOT_ABOVE: f32 = 8.0;

/// The ground height under (x, y), looking down from a height; None where there is none.
pub type Ground<'a> = &'a dyn Fn(f32, f32, f32) -> Option<f32>;

/// What `steer` does with a puppet this tick: decided here without the game, done by `steer`.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Put it here: (position, heading or None to keep its own, velocity).
    pub place: Option<([f32; 3], Option<f32>, [f32; 3])>,
    /// Send it walking: (to, blend, heading at the end).
    pub go: Option<([f32; 3], f32, f32)>,
    /// `place` is a jump onto the spot (counted), not a blend.
    pub snapped: bool,
    /// A height blend began this tick.
    pub lift_began: bool,
    /// How far behind it is (m, on the ground plane) and how far it may be.
    pub err: f32,
    pub room: f32,
}

/// Where a snapped puppet is put: on its player's spot, and for a grounded player on the ground
/// of this world there (the heights of two worlds differ by a little at best).
fn spot(p: &Pose, air: bool, ground: Ground) -> [f32; 3] {
    if air {
        return p.pos;
    }
    let [x, y, z] = p.pos;
    let below = ground(x, y, z + PED_ORIGIN).map(|g| g + PED_ORIGIN).filter(|g| z - g <= SPOT_BELOW);
    // nothing under the player's height: this world's ground may be above it
    let found = below.or_else(|| ground(x, y, z + SPOT_ABOVE).map(|g| g + PED_ORIGIN).filter(|g| *g > z));
    [x, y, found.unwrap_or(z)]
}

/// The height the ground of this world has for a puppet at `cur`, at the height `z` its grounded
/// player stands at: Some only when there is ground at that height (another floor, a bridge).
fn level_at(cur: [f32; 3], z: f32, ground: Ground) -> Option<f32> {
    let g = ground(cur[0], cur[1], z + PED_ORIGIN)? + PED_ORIGIN;
    ((g - z).abs() <= Z_FREE).then_some(g)
}

/// The decisions of `steer`: a puppet at `cur` whose player is shown at `p` (`air`: off the
/// ground). Counts snaps and blends in `w`.
#[allow(clippy::too_many_arguments)]
pub fn plan(w: &mut Walk, now: Instant, cur: [f32; 3], p: Pose, air: bool, aiming: bool, rule: u8, ground: Ground) -> Plan {
    let dt = w.ticked.map_or(0.01, |at| now.duration_since(at).as_secs_f32()).clamp(0.001, 0.1);
    w.ticked = Some(now);
    let err = (cur[0] - p.pos[0]).hypot(cur[1] - p.pos[1]);
    let speed = p.vel[0].hypot(p.vel[1]);
    // how fast the game really walks it: only in steady going, near its player, over flat steps
    let k = if (1.0..2.5).contains(&speed) { Some(0) } else if (3.5..5.5).contains(&speed) { Some(1) } else { None };
    if let Some(k) = k.filter(|_| err < 3.0 && w.ticked.is_some() && w.paced.is_some_and(|at| now.duration_since(at) > Duration::from_secs(1))) {
        let moved = (cur[0] - w.at[0]).hypot(cur[1] - w.at[1]);
        if moved < 0.3 {
            w.paced_by[k].0 += moved;
            w.paced_by[k].1 += speed * dt;
        }
    }
    w.at = cur;
    w.error = err;
    w.worst = w.worst.max(err);
    if speed >= w.peak || w.peak_at.is_none_or(|at| now.duration_since(at) > PEAK_FOR) {
        w.peak = speed;
        w.peak_at = Some(now);
    }
    if aiming {
        w.aimed = Some(now);
    }
    let room = snap_room(rule, w.peak, w.aimed.is_some_and(|at| now.duration_since(at) < AIM_ROOM_FOR));
    // getting up after its player came back from the dead: room for that
    let room = if w.revived.is_some_and(|at| now.duration_since(at) < REVIVE_GRACE) { room.max(HARD_MIN) } else { room };
    if let Some(prev) = w.err_prev {
        w.rate += ((err - prev) / dt - w.rate) * (1.0 - (-dt / RATE_TAU).exp());
    }
    w.err_prev = Some(err);
    let mut out = Plan { err, room, ..Plan::default() };
    let snap = |w: &mut Walk, mut out: Plan| {
        w.snaps += 1;
        w.tasked = None;
        w.idle_heading = None;
        (w.err_prev, w.rate, w.over) = (None, 0.0, None);
        (w.carried, w.lifting, w.off_level, w.held) = (false, false, None, None);
        out.snapped = true;
        out.place = Some((spot(&p, air, ground), Some(p.heading), p.vel));
        out
    };
    // far behind on the ground plane (a teleport, a lag spike): on the spot; past its room only
    // when it is not on its way back
    if err <= room {
        w.over = None;
    }
    let long_over = err > room && now.duration_since(*w.over.get_or_insert(now)) >= OVER_FOR;
    if err > hard_room(room) || (long_over && w.rate > -CLOSING) {
        return snap(w, out);
    }
    let dz = p.pos[2] - cur[2];
    // far off in height alone: under the map (a puppet waits 40 m under the car its player
    // drives, and is back on foot when the player gets out), fallen through, or a teleport
    // straight up or down
    if dz.abs() > Z_HARD {
        return snap(w, out);
    }
    let k = 1.0 - (-dt / Z_BLEND).exp();
    if air && (w.carried || dz.abs() > Z_FREE) {
        out.lift_began = !w.carried;
        w.lifts += u32::from(!w.carried);
        let from = w.held.filter(|_| w.carried).unwrap_or(cur);
        (w.carried, w.lifting, w.off_level) = (true, false, None);
        // no ground to walk on: carried along the track's velocity, the rest of the way blended
        let mut pos = [0.0; 3];
        for i in 0..3 {
            let carried = from[i] + p.vel[i] * dt;
            pos[i] = carried + ((p.pos[i] - carried) * k).clamp(-CARRY_RATE * dt, CARRY_RATE * dt);
        }
        w.held = Some(pos);
        out.place = Some((pos, Some(p.heading), [(pos[0] - from[0]) / dt, (pos[1] - from[1]) / dt, (pos[2] - from[2]) / dt]));
        // walking starts over when it is let go
        w.tasked = None;
        w.idle_heading = None;
        return out;
    }
    if std::mem::take(&mut w.carried) {
        w.held = None;
    }
    if dz.abs() <= Z_LEVEL {
        w.off_level = None;
    } else if !w.lifting && !air {
        let since = *w.off_level.get_or_insert(now);
        if now.duration_since(since) >= Z_PATIENCE && err <= Z_NEAR && w.probed.is_none_or(|at| now.duration_since(at) >= Z_PROBE_EVERY) {
            w.probed = Some(now);
            if level_at(cur, p.pos[2], ground).is_some() {
                w.lifting = true;
                w.held = None;
                w.lifts += 1;
                out.lift_began = true;
            }
        }
    }
    if w.lifting {
        let from = w.held.map_or(cur[2], |h| h[2]);
        match level_at(cur, p.pos[2], ground).map(|z| z - from) {
            Some(e) if e.abs() > Z_HARD => return snap(w, out),
            Some(e) if e.abs() > Z_DONE => {
                let step = (e * k).clamp(-Z_RATE * dt, Z_RATE * dt);
                // up or down only: it keeps walking by itself meanwhile
                let pos = [cur[0], cur[1], from + step];
                w.held = Some(pos);
                out.place = Some((pos, None, [0.0, 0.0, step / dt]));
            }
            _ => (w.lifting, w.off_level, w.held) = (false, None, None),
        }
    }
    let (pace, _) = pace_of(speed);
    // where it is against its player's way: ahead (+) or behind (-)
    let along = if speed >= 0.3 { ((cur[0] - p.pos[0]) * p.vel[0] + (cur[1] - p.pos[1]) * p.vel[1]) / speed } else { 0.0 };
    let (pace, blend) = if pace != 0 { follow(speed, err, along) } else { (0, 0.0) };
    if w.pace != pace {
        w.paced = Some(now);
    }
    if pace == 0 {
        // standing: let it idle, facing the remote's way
        let turned = |hd: f32| ((p.heading - hd + 540.0).rem_euclid(360.0) - 180.0).abs() > 10.0;
        // sent the last bit to its spot and there now: stood and turned once more
        let arrived = w.closing && err <= 0.6;
        if w.pace != 0 || w.idle_heading.is_none_or(turned) || arrived {
            w.pace = 0;
            w.idle_heading = Some(p.heading);
            w.closing = err > 0.6;
            // short of the spot: there first, at the speed that closes the gap
            let blend = if err <= 0.6 { 0.0 } else { chase(0.0, err).1 };
            out.go = Some((p.pos, blend, p.heading));
            w.tasked = Some(now);
        }
        return out;
    }
    w.closing = false;
    if w.pace == pace && w.tasked.is_some_and(|at| now.duration_since(at) < if aiming { AIM_RETASK } else { RETASK }) {
        return out;
    }
    // an aiming ped slows down within a couple of metres of where it is told to go (the game's
    // aiming walk), so it is sent farther ahead: at least AIM_AHEAD m along its way
    let reach = if aiming { LOOKAHEAD.max(AIM_AHEAD / speed.max(0.3)) } else { LOOKAHEAD };
    out.go = Some(([p.pos[0] + p.vel[0] * reach, p.pos[1] + p.vel[1] * reach, p.pos[2]], blend, p.heading));
    w.pace = pace;
    w.idle_heading = None;
    w.tasked = Some(now);
    out
}

/// Script thread: moves a person puppet like a person. The game simulates it (gravity,
/// collision, its own walk and idle animations); we give it a go-to task toward where the remote
/// is heading, at the remote's pace, and turn it to the remote's heading when idle. Only when it
/// is far behind on the ground plane (a teleport, a lag spike) is it put on the spot; its height
/// is the game's business while its player is on ground (see `plan`).
#[allow(clippy::too_many_arguments)]
fn steer(h: &Host, e: [u64; 2], track: &Track, t: f64, w: &mut Walk, now: Instant, air: bool, aiming: bool, rule: u8) -> i32 {
    let n = |id: u64, a: &[u64]| h.native(id, a).ok();
    let Some(p) = track.at(t) else { return OK };
    let Some(cur) = n(GET_ENTITY_COORDS, &[e[0], e[1], 0]).map(|r| to_v3(&r)) else { return ERR_NO_NATIVE };
    if !w.settled {
        w.settled = true;
        // spawned in or on a car: out to the side, clear of it
        if let Some(c) = h.nearby(NEARBY_VEHICLES, cur, 2.5, 1).first() {
            let (dx, dy) = (cur[0] - c.pos[0], cur[1] - c.pos[1]);
            let l = dx.hypot(dy).max(0.1);
            let out = [c.pos[0] + dx / l * 3.5, c.pos[1] + dy / l * 3.5, p.pos[2]];
            return h.place_entity(e, out, p.heading, Some([0.0; 3]));
        }
    }
    let (pace, tasked) = (w.pace, w.tasked);
    let ground = |x: f32, y: f32, from: f32| h.ground_z(x, y, from);
    let out = plan(w, now, cur, p, air, aiming, rule, &ground);
    if SNAP_LOG.load(Ordering::Relaxed) && (out.snapped || out.lift_began) {
        let what = if out.snapped { "snap" } else { "height blend" };
        // where the puppet was against its player's way: along (+ ahead, - behind) and across,
        // its own speed, and how long ago its player came back from the dead or changed pace
        let own = n(GET_ENTITY_VELOCITY, &[e[0], e[1], 0]).map_or([0.0; 3], |r| to_v3(&r));
        let rad = p.heading.to_radians();
        let (fx, fy) = (-rad.sin(), rad.cos());
        let (dx, dy) = (cur[0] - p.pos[0], cur[1] - p.pos[1]);
        let ago = |t: Option<Instant>| t.map(|t| now.duration_since(t).as_millis());
        h.log(&format!(
            "{what}: {:.1} m behind (limit {:.1}), dz {:.1}, in the air {air}, put at {:?}, target speed {:.1}, pace {pace}, tasked {:?} ms ago, delay {:.0} ms, aiming {aiming}, rule {rule}, along {:.1} across {:.1}, own speed {:.1}, revived {:?} ms ago, paced {:?} ms ago",
            out.err,
            out.room,
            cur[2] - p.pos[2],
            out.place.map(|x| x.0),
            p.vel[0].hypot(p.vel[1]),
            tasked.map(|t| now.duration_since(t).as_millis()),
            track.delay() * 1000.0,
            dx * fx + dy * fy,
            (dx * fy - dy * fx).abs(),
            own[0].hypot(own[1]),
            ago(w.revived),
            ago(w.paced)
        ));
    }
    let mut res = OK;
    if let Some((pos, heading, vel)) = out.place {
        res = match heading {
            Some(hd) => h.place_entity(e, pos, hd, Some(vel)),
            None => {
                // a height blend under a walking puppet: its own heading and its own speed over
                // the ground stay
                let hd = n(GET_ENTITY_HEADING, &e).map_or(p.heading, |r| f32::from_bits(r[0] as u32));
                let own = n(GET_ENTITY_VELOCITY, &[e[0], e[1], 0]).map_or(p.vel, |r| to_v3(&r));
                h.place_entity(e, pos, hd, Some([own[0], own[1], vel[2]]))
            }
        };
    }
    if let Some((to, blend, heading)) = out.go {
        h.ped_move(e, to, blend, heading);
    }
    res
}

/// Worker: read the trainer's spawn journal and queue the model for the script thread. The
/// worker may block on disk; the script thread never does. The file is rewritten for every
/// spawn, so a changed stamp is news even when the model is the same as the last one.
fn poll_journal(now: Instant) {
    let Some(path) = crate::carpool::journal_path() else {
        with(|s| {
            let _ = s.carpool.journal.observe(None, None);
        });
        return;
    };
    let stamp = std::fs::metadata(&path).ok().and_then(|m| {
        let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        Some((at, m.len()))
    });
    let text = if stamp.is_some() { std::fs::read_to_string(&path).ok() } else { None };
    let model = text.as_deref().and_then(crate::carpool::journal_model);
    with(|s| {
        let fresh = s.carpool.journal.observe(stamp, model);
        if let Some(model) = fresh
            && s.carpool.plugin_spawning == 0
            && !s.carpool.plugin_spawn.is_some_and(|t| now.saturating_duration_since(t) < SHARE_QUIET)
        {
            s.carpool.pending = Some((model, now + crate::carpool::PENDING));
        }
    });
}

/// Host: a joiner's share, queued for the worker to make one copy. Refused when it is not ours to
/// make (not hosting), already made or queued, the queue is full, or that player already has
/// MAX_LOCAL copies (one player cannot push the others' cars out of SHARED_CARS).
fn host_take_share(s: &mut Shared, slot: u8, id: u16, model: u64, pos: [f32; 3], heading: f32) -> bool {
    let held = s.carpool.peers.keys().filter(|(owner, _)| *owner == slot).count() + s.carpool.requests.iter().filter(|(owner, ..)| *owner == slot).count();
    let ok = s.role == Some(Role::Host)
        && s.carpool.requests.len() < SHARED_CARS
        && held < crate::carpool::MAX_LOCAL
        && !s.carpool.peers.contains_key(&(slot, id))
        && !s.carpool.requests.iter().any(|(owner, queued, ..)| *owner == slot && *queued == id);
    if ok {
        s.carpool.requests.push((slot, id, model, pos, heading));
    }
    ok
}

/// Joiner: the host's copy of our shared car `id` is gone. Our own car is the player's: it stays
/// in our world and is not deleted; it is no longer shared, nor shared again.
fn joiner_share_gone(s: &mut Shared, id: u16) {
    if let Some(car) = s.carpool.local.remove(&id) {
        s.carpool.own_cars.remove(&car);
        s.carpool.unshared.insert(car);
    }
}

/// The look a puppet is given. `K=` with no kits says nothing about clothes (the trainer reads
/// no kits on many bodies, a Play-as model such as "mandy" among them), but the trainer takes it
/// as "wear nothing" and undresses the puppet: it is left out, so the puppet keeps the clothes
/// its model spawned with. The sizes (`S=`) still go.
fn puppet_look(look: &str, story: bool) -> String {
    look.split(';').filter(|part| part.trim() != "K=" && (story || !part.trim_start().starts_with("K="))).collect::<Vec<_>>().join(";")
}

/// The people and cars the trainer lets one plugin keep at once (its MAX_PLUGIN_PEDS); a spawn
/// past it fails with no word from the trainer (a player's car puppet stayed invisible).
const TRAINER_ENTITY_CAP: usize = 64;

/// What we have spawned and not yet deleted: it all counts against the trainer's cap.
fn owned_entities(s: &Shared) -> usize {
    let live = |p: Puppet| usize::from(matches!(p, Puppet::Live(_)));
    s.players.values().map(|r| live(r.puppet) + live(r.car)).sum::<usize>()
        + s.mirrors.values().map(|m| live(m.puppet)).sum::<usize>()
        + s.to_delete.len()
        + s.kept.len()
        + s.shared_cars.len()
        + usize::from(s.model_probe.is_some())
}

/// Room left for one more mirrored person or car: what the players' puppets and cars still need
/// (a ped and a car each, less what they already have) stays free.
fn mirror_has_room(owned: usize, reserve: usize) -> bool {
    owned + 1 + reserve <= TRAINER_ENTITY_CAP
}

/// The players' puppets and cars not made yet (a ped and a car for each player).
fn player_reserve(s: &Shared) -> usize {
    s.players.values().map(|r| usize::from(!matches!(r.puppet, Puppet::Live(_))) + usize::from(!matches!(r.car, Puppet::Live(_)))).sum()
}

/// Before a player's puppet or car is made with the trainer's cap reached: one mirrored entity
/// goes to make room (it is made again once there is room). Returns it, for the worker to delete.
fn room_for_a_player(s: &mut Shared, now: Instant) -> Option<[u64; 2]> {
    if owned_entities(s) < TRAINER_ENTITY_CAP {
        return None;
    }
    // a parked car or a person far away first: the last one in the list is as good as any
    let m = s.mirrors.values_mut().filter(|m| matches!(m.puppet, Puppet::Live(_))).last()?;
    let Puppet::Live(e) = std::mem::replace(&mut m.puppet, Puppet::Failed(now)) else { return None };
    Some(e)
}

/// One of our own vehicle spawns (puppets, mirrors): the trainer journal it writes is not a car
/// the player made. Marked for the whole spawn and SHARE_QUIET after it.
fn own_vehicle_spawn<R>(spawn: impl FnOnce() -> R) -> R {
    with(|s| s.carpool.plugin_spawning += 1);
    let r = spawn();
    with(|s| {
        s.carpool.plugin_spawning = s.carpool.plugin_spawning.saturating_sub(1);
        s.carpool.plugin_spawn = Some(Instant::now());
    });
    r
}

/// Joiner: record a local car and queue its one share message, unless it is already shared or
/// the per-player cap is full.
fn share_local(s: &mut Shared, handle: [u64; 2], model: u64, pos: [f32; 3], heading: f32) {
    s.carpool.own_cars.insert(handle, model);
    if s.carpool.local.values().any(|v| *v == handle) || s.carpool.local.len() >= crate::carpool::MAX_LOCAL {
        return;
    }
    let id = crate::carpool::next_share_id(&mut s.carpool.next_id, &s.carpool.local);
    s.carpool.local.insert(id, handle);
    s.carpool.out.push(ShareOut::Share { id, model, pos, heading });
}

/// Joiner: a trainer-spawned car near us is shared once, and a local shared car that is gone
/// (destroyed, removed, or entered) is withdrawn. The trainer writes the model hash to its
/// journal; the game's vehicle list gives the handle and the place. The journal is not enough
/// alone: a failed spawn writes it too, and ambient cars have models as well.
fn car_share_tick(h: &Host, s: &mut Shared, now: Instant) {
    if s.role != Some(Role::Joiner) || s.carpool.scan.is_some_and(|t| now.duration_since(t) < SHARE_SCAN) {
        return;
    }
    s.carpool.scan = Some(now);
    let exists = |e: [u64; 2]| h.native(DOES_ENTITY_EXIST, &e).is_ok_and(|r| r[0] & 0xff != 0);
    let gone: Vec<(u16, [u64; 2])> = s.carpool.local.iter().filter(|(_, e)| **e == s.own_vehicle || !exists(**e)).map(|(id, e)| (*id, *e)).collect();
    for (id, car) in gone {
        s.carpool.local.remove(&id);
        if !exists(car) {
            s.carpool.own_cars.remove(&car);
        }
        s.carpool.out.push(ShareOut::Gone(id));
    }
    // "Spawn and sit in": the journal can arrive while we drive it. Until we get out, the
    // player car sync is the right one; after that, share this exact handle.
    if let Some((model, _)) = s.carpool.pending
        && s.own.is_some_and(|o| o.vehicle == model)
        && s.own_vehicle[0] != 0
    {
        s.carpool.pending_own = Some((s.own_vehicle, model));
    }
    // A car we were sitting in when it spawned: once we are out and it still exists, share it.
    if let Some((handle, model)) = s.carpool.pending_own {
        if s.own_vehicle == handle {
            // still driving it
        } else if exists(handle) {
            let pos = h.native(GET_ENTITY_COORDS, &[handle[0], handle[1], 0]).map(|r| to_v3(&r)).ok();
            let heading = h.native(GET_ENTITY_HEADING, &handle).map_or(0.0, |r| f32::from_bits(r[0] as u32)).rem_euclid(360.0);
            if let Some(pos) = pos.filter(|p| p.iter().all(|c| c.is_finite())) {
                share_local(s, handle, model, pos, heading);
                s.carpool.pending = None;
            }
            s.carpool.pending_own = None;
        } else {
            s.carpool.pending_own = None;
        }
    }
    let Some(own) = s.own.map(|o| o.pos) else { return };
    let cars = h.nearby(NEARBY_VEHICLES, own, crate::carpool::REACH, 32);
    let mut excluded: HashSet<[u64; 2]> = s.carpool.local.values().copied().collect();
    excluded.extend(s.mirrors.values().filter_map(|m| if m.vehicle { if let Puppet::Live(e) = m.puppet { Some(e) } else { None } } else { None }));
    excluded.extend(s.players.values().filter_map(|r| if let Puppet::Live(e) = r.car { Some(e) } else { None }));
    excluded.insert(s.own_vehicle);
    excluded.extend(s.carpool.unshared.iter().copied());
    // cars that no longer exist are forgotten (both lists stay as small as the cars around)
    if s.carpool.own_cars.len() + s.carpool.unshared.len() > OWN_CARS_CHECK {
        s.carpool.own_cars.retain(|c, _| exists(*c));
        s.carpool.unshared.retain(|c| exists(*c));
    }
    // A car we made earlier is empty again after we drove it: share it once more. The player
    // car sync takes over while we sit in it, so this only runs on foot.
    let again: Vec<([u64; 2], u64)> = s.carpool.own_cars.iter().filter(|(h, _)| **h != s.own_vehicle && !excluded.contains(*h) && !s.carpool.local.values().any(|v| v == *h) && exists(**h)).map(|(h, m)| (*h, *m)).collect();
    for (handle, model) in again {
        let pos = h.native(GET_ENTITY_COORDS, &[handle[0], handle[1], 0]).map(|r| to_v3(&r)).ok();
        let heading = h.native(GET_ENTITY_HEADING, &handle).map_or(0.0, |r| f32::from_bits(r[0] as u32)).rem_euclid(360.0);
        if let Some(pos) = pos.filter(|p| p.iter().all(|c| c.is_finite())) {
            share_local(s, handle, model, pos, heading);
        }
    }
    let recent: HashSet<[u64; 2]> = s.carpool.first_seen.iter().filter(|(_, at)| now.duration_since(**at) < Duration::from_secs(1)).map(|(h, _)| *h).collect();
    if let Some((model, until)) = s.carpool.pending {
        if now <= until && s.carpool.local.len() < crate::carpool::MAX_LOCAL {
            if let Some(car) = crate::carpool::candidate(model, own, &cars, &s.carpool.known, &recent, &excluded) {
                let heading = h.native(GET_ENTITY_HEADING, &car.handle).map_or(0.0, |r| f32::from_bits(r[0] as u32)).rem_euclid(360.0);
                share_local(s, car.handle, car.model, car.pos, heading);
                s.carpool.pending = None;
            }
        } else if now > until {
            s.carpool.pending = None;
            h.log(&format!("Altify MP: the trainer made a {model:016x}, but no new car of it was found within {} m: not shared", crate::carpool::REACH));
        }
    }
    // Keep the previous scan as the baseline. A car seen a moment before the journal is in
    // `first_seen` and is allowed through `recent`; an old same-model car is not.
    for car in &cars {
        s.carpool.first_seen.entry(car.handle).or_insert(now);
    }
    let current: HashSet<[u64; 2]> = cars.iter().map(|c| c.handle).collect();
    s.carpool.first_seen.retain(|h, _| current.contains(h));
    if s.carpool.pending.is_none() {
        s.carpool.known = current;
    }
}

/// Host: the clock, the weather and the ambient entities near any player.
fn host_world(h: &Host, s: &mut Shared, now: Instant) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    static PICK: Mutex<Option<Selector>> = Mutex::new(None);
    {
        let mut l = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if l.is_some_and(|t| now.duration_since(t) < SNAPSHOT_EVERY) {
            return;
        }
        *l = Some(now);
    }
    let n = |id: u64, a: &[u64]| h.native(id, a).ok();
    let hh = n(GET_CLOCK_HOURS, &[]).map_or(12, |r| r[0] as u8 % 24);
    let mm = n(GET_CLOCK_MINUTES, &[]).map_or(0, |r| r[0] as u8 % 60);
    let w = n(GET_PREV_WEATHER_TYPE_HASH, &[]).map_or(0, |r| r[0] as u32);
    s.world_now = Some((hh, mm, 0, w));

    let mut players: Vec<[f32; 3]> = s.players.values().filter_map(|r| r.last.map(|l| l.pos)).collect();
    players.extend(s.own.map(|o| o.pos));
    if players.len() < 2 {
        s.snapshot = None; // nobody else to stream to
        return;
    }
    // never stream our own puppets, or our own car (the joiners see it as our player vehicle)
    let mut ours: Vec<[u64; 2]> = s.players.values().flat_map(|r| [r.puppet, r.car]).filter_map(|p| if let Puppet::Live(e) = p { Some(e) } else { None }).collect();
    ours.push(s.own_vehicle);
    // players close together share one scan (the pool walk is the cost)
    let mut centres: Vec<[f32; 3]> = Vec::new();
    for p in &players {
        if !centres.iter().any(|c| (c[0] - p[0]).hypot(c[1] - p[1]) < MERGE_SCAN) {
            centres.push(*p);
        }
    }
    let t = secs(epoch(), now);
    let mut pick = PICK.lock().unwrap_or_else(|p| p.into_inner());
    let pick = pick.get_or_insert_with(Selector::default);
    // twice the budget per scan: what is streamed keeps its place even when nearer ones crowd it
    // (world::pick), so it must be in the scan
    let mut scan = |kind: u32, max: usize| -> Vec<(Nearby, u16)> {
        let mut all: Vec<Nearby> = Vec::new();
        for p in &centres {
            for e in h.nearby(kind, *p, RADIUS + MERGE_SCAN, 2 * max) {
                if !ours.contains(&e.handle) && e.handle != s.own_ped && !all.iter().any(|a| a.handle == e.handle) {
                    all.push(e);
                }
            }
        }
        let cands: Vec<Candidate> = all.iter().map(|e| Candidate { key: e.handle, pos: e.pos }).collect();
        pick.choose(kind == NEARBY_VEHICLES, &cands, &players, t).into_iter().map(|(i, id)| (all[i], id)).collect()
    };
    let peds = scan(NEARBY_PEDS, MAX_PEDS);
    let vehs = scan(NEARBY_VEHICLES, MAX_VEHS);
    let pid = &pick.peds;
    // natives this snapshot: the clock and weather, a heading and a velocity each, a driver a car
    s.mirror_cost.host_natives += 3 + 2 * (peds.len() + vehs.len()) as u64 + vehs.len() as u64;
    s.mirror_cost.streamed = (peds.len() as u32, vehs.len() as u32);
    let hv = |e: &Nearby| {
        let hd = n(GET_ENTITY_HEADING, &e.handle).map_or(0.0, |r| f32::from_bits(r[0] as u32)).rem_euclid(360.0);
        let v = n(GET_ENTITY_VELOCITY, &[e.handle[0], e.handle[1], 0]).map_or([0.0; 3], |r| to_v3(&r));
        let v = if v.iter().all(|c| c.is_finite() && c.abs() < 400.0) { v } else { [0.0; 3] };
        (if hd.is_finite() { hd } else { 0.0 }, v)
    };
    let mut veh_handles: HashMap<u16, [u64; 2]> = HashMap::new();
    let paints = s.paints.clone();
    let ped_out: Vec<EntPed> = peds
        .iter()
        .map(|&(e, id)| {
            let (heading, vel) = hv(&e);
            EntPed { id, model: e.model, pos: e.pos, heading, vel, mv: Move::from_speed((vel[0] * vel[0] + vel[1] * vel[1]).sqrt()) }
        })
        .collect();
    let veh_out: Vec<EntVeh> = vehs
        .iter()
        .map(|&(e, id)| {
            let (heading, vel) = hv(&e);
            veh_handles.insert(id, e.handle);
            // the driver, if it is one of the peds we stream
            let driver = n(GET_PED_IN_VEHICLE_SEAT, &[e.handle[0], e.handle[1], (-1i64) as u64]).map(|r| [r[0], r[1]]).filter(|d| d[0] != 0).and_then(|d| pid.id_of(d)).unwrap_or(NO_DRIVER);
            let owner = s.carpool.owners.get(&e.handle).copied();
            EntVeh { id, model: e.model, pos: e.pos, heading, vel, driver, colour: [paints.get(&e.handle).copied().unwrap_or(0), 0], owner }
        })
        .collect();
    s.paints.retain(|h, _| veh_handles.values().any(|v| v == h));
    s.veh_handles = veh_handles;
    s.snapshot = Some((clock_ms(now), ped_out, veh_out));
}

// ---------------------------------------------------------------------------------------------
// worker thread

pub struct Worker {
    client: Option<Client>,
    last_state: Instant,
    last_world: Instant,
    last_redraw: Instant,
    last_look: Option<Instant>,
    room: String,
    /// The trainer journal is read on the worker, not the script thread.
    last_journal: Option<Instant>,
    /// A skin was picked (/skin or the saved one for this world): the real model is not sent.
    skin_chosen: bool,
    /// The model key sent as our skin (our real model).
    sent_model: u64,
    /// Joiner: the pass and typed address of the world we are in, for rejoining after the host
    /// dropped; whether we got in; and the next try (when, which).
    joined_with: Option<(String, Option<std::net::SocketAddr>)>,
    was_ready: bool,
    rejoin: Option<(Instant, u8)>,
    /// Joiner: the instance number of the hosting we were in (0: none yet).
    party: u64,
    /// The dev link: what we send (paced), our snapshot counter, when we last answered each
    /// asker, and the build line each player sent (shown as they sent it, never parsed).
    dev_out: crate::devlink::Outbox,
    dev_id: u16,
    dev_answered: BTreeMap<u8, Instant>,
    dev_builds: BTreeMap<u8, String>,
    /// A long stop of the game's scripts was written to the log (once per stop).
    stall_noted: bool,
}

/// `devlink=0` turns the dev link off: nothing sent, everything received ignored.
pub static DEVLINK: AtomicBool = AtomicBool::new(true);

/// Our build line (the DLL hash is read once).
fn own_build() -> String {
    static SHA: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    // the file this module was loaded from (the running build), not "altify_mp.dll" in its folder
    let sha = SHA.get_or_init(|| crate::workshop::module_path().and_then(|p| crate::workshop::sha256_file(&p)));
    crate::devlink::build_line(env!("CARGO_PKG_VERSION"), crate::proto::VERSION, sha.as_deref())
}

/// Appends to the dev link log; a failure is logged once.
fn dev_log(entry: &str) {
    static FAILED: AtomicBool = AtomicBool::new(false);
    if let Err(e) = crate::devlink::append(&crate::devlink::log_dir(), entry)
        && !FAILED.swap(true, Ordering::Relaxed)
        && let Some(h) = crate::ws_api::host()
    {
        h.log(&format!("error: could not write the dev link log: {e}"));
    }
}

/// `/mpdev <text>`.
pub fn dev_verb(rest: &str) -> String {
    if !DEVLINK.load(Ordering::Relaxed) {
        return "the dev link is off (devlink=0)".into();
    }
    let text = crate::devlink::sanitize_text(rest.trim());
    if text.trim().is_empty() {
        return "mpdev <text>: a note for every player's dev link log".into();
    }
    if with(|s| s.role.is_none()) {
        return "not in a world".into();
    }
    queue(Cmd::DevNote(text));
    String::new()
}

/// `/mpdiag`.
pub fn diag_verb() -> String {
    if !DEVLINK.load(Ordering::Relaxed) {
        return "the dev link is off (devlink=0)".into();
    }
    if with(|s| s.role.is_none()) {
        return "not in a world".into();
    }
    queue(Cmd::DevDiag);
    "asking every player for a diagnostic snapshot (saved to the dev link log)".into()
}

/// Our diagnostic snapshot: build, core, role and links, /mpdebug, the last error lines.
fn diag_text(h: &Host, dropped: (u32, u32)) -> String {
    let (role, me, paths) = with(|s| (s.role, s.me, s.paths.clone()));
    let mut out = format!("{}\ncore worldsmith {}\nrole {:?} slot {:?}\ndev link dropped: received over rate {}, not sent (queue full) {}", own_build(), h.host_version(), role, me, dropped.0, dropped.1);
    for (slot, p) in &paths {
        out.push_str(&format!("\nlink #{slot} {p}"));
    }
    out.push_str("\n--- /mpdebug\n");
    out.push_str(&debug_text());
    let errors = crate::devlink::recent_errors();
    out.push_str(&format!("\n--- last error lines ({})", errors.len()));
    for e in errors {
        out.push_str(&format!("\n{e}"));
    }
    crate::devlink::sanitize_text(&out)
}

fn say(h: &Host, text: &str) {
    h.say(&format!("[MP] {text}"));
    // and in the trainer's log, for support (what the player was told, and when)
    h.log(&format!("chat: {text}"));
}

impl Default for Worker {
    fn default() -> Self {
        Self::new()
    }
}

impl Worker {
    pub fn new() -> Self {
        Worker { client: None, last_state: Instant::now(), last_world: Instant::now(), last_redraw: Instant::now(), last_look: None, room: String::new(), last_journal: None, skin_chosen: false, sent_model: 0, joined_with: None, was_ready: false, rejoin: None, party: 0, dev_out: Default::default(), dev_id: 0, dev_answered: BTreeMap::new(), dev_builds: BTreeMap::new(), stall_noted: false }
    }

    /// Every few ms on the plugin's own thread.
    pub fn step(&mut self, h: &Host) {
        let cmds = std::mem::take(&mut *CMDS.lock().unwrap_or_else(|p| p.into_inner()));
        for c in cmds {
            self.command(h, c);
        }
        let now = Instant::now();
        if self.last_journal.is_none_or(|t| now.duration_since(t) >= SHARE_SCAN) {
            self.last_journal = Some(now);
            poll_journal(now);
        }
        let Some(c) = self.client.as_mut() else {
            self.cleanup_puppets(h);
            self.try_rejoin(h, now);
            return;
        };
        let events = c.poll(now);
        let links = c.links();
        let role = c.session().role;
        // /players: the path, its round trip and loss, and (host) how often the joiner gets the world
        let paths: BTreeMap<u8, String> = c
            .paths()
            .into_iter()
            .map(|(s, p)| {
                let l = links.get(&s).copied().unwrap_or_default();
                let world = (role == Role::Host).then(|| c.session().mirror_rate_of(s));
                (s, link_text(p, l, c.session().link_of(s), world))
            })
            .collect();
        let traffic: Vec<String> = c.session().bandwidth().iter().map(|(slot, r)| r.line(*slot, paths.get(slot).map_or("connecting", String::as_str))).collect();
        for e in events {
            if let Event::Closed(why) = &e {
                self.closed(h, why, role, now);
                return;
            }
            if matches!(e, Event::Ready { .. }) {
                self.was_ready = true;
                // back in after the host dropped: the same hosting, or another one on this pass
                let instance = self.client.as_ref().map_or(0, |c| c.session().instance());
                if role == Role::Joiner && self.rejoin.is_some() && self.party != 0 && instance != self.party {
                    say(h, "note: this is a new world on this pass (the host restarted it, or another party uses the same pass)");
                }
                self.party = instance;
                self.rejoin = None;
            }
            self.event(h, e);
        }
        let Some(c) = self.client.as_mut() else { return };
        let in_vehicle = h.player().is_some_and(|p| p.vehicle != 0);
        let (own, snap, world) = with(|s| {
            s.traffic = traffic;
            s.paths = paths;
            s.in_vehicle = in_vehicle;
            (s.own, if role == Role::Host { s.snapshot.take() } else { None }, s.world_now)
        });
        // our real model (Jason, Lucia, a Play-as body) as our skin, unless one was chosen
        let real = with(|s| s.own_model_key);
        if !self.skin_chosen && real != 0 && real != self.sent_model {
            self.sent_model = real;
            let _ = c.set_skin(&format!("{real:016x}"));
        }
        // the game runs no scripts (paused): only the network, nothing that waits for the game
        let seen = *TICK_SEEN.lock().unwrap_or_else(|p| p.into_inner());
        let stopped = scripts_stopped(seen, now);
        // a long stop is written down once (a pause menu, a loading screen, or the game stalled)
        match (seen.map(|t| now.saturating_duration_since(t)), self.stall_noted) {
            (Some(d), false) if d >= STALL_NOTE => {
                self.stall_noted = true;
                h.log(&format!("Altify MP: the game has run no scripts for {} s (paused, loading or stalled); the connection is kept", d.as_secs()));
            }
            (Some(d), true) if d < PAUSE_GAP => {
                self.stall_noted = false;
                h.log("Altify MP: the game runs scripts again");
            }
            _ => {}
        }
        // our look, every few seconds: sent when it changed
        if !stopped && self.last_look.is_none_or(|t| now.duration_since(t) >= LOOK_EVERY) {
            self.last_look = Some(now);
            if let Some(l) = h.player_look() {
                c.set_look(&l);
            }
        }
        if now.duration_since(self.last_state) >= STATE_EVERY
            && let Some(o) = own
        {
            self.last_state = now;
            c.set_state(o);
        }
        if let Some((t, p, v)) = snap {
            c.send_entities(t, &p, &v);
        }
        if role == Role::Host
            && now.duration_since(self.last_world) >= WORLD_EVERY
            && let Some((hh, mm, ss, w)) = world
        {
            self.last_world = now;
            c.send_world(hh, mm, ss, w);
        }
        // the dev link: one message every 200 ms (network only, so also while the game is paused)
        if let Some(o) = self.dev_out.due(now)
            && let Err(e) = c.dev(o.to, o.kind, o.id, o.part, o.parts, &o.text)
        {
            h.log(&format!("dev link: not sent: {e}"));
        }
        if stopped {
            return;
        }
        // hits on puppets go to their players; the host's paint reads; seats; shared cars
        let (hits, paint_job, requests, shares, gone) = with(|s| {
            let job = s.veh_handles.values().find(|v| !s.paints.contains_key(*v)).copied();
            (std::mem::take(&mut s.hits_out), job, std::mem::take(&mut s.car_requests), std::mem::take(&mut s.carpool.requests), std::mem::take(&mut s.carpool.gone))
        });
        for (slot, amount) in hits {
            c.report_hit(slot, amount, 0);
        }
        if let Some(v) = paint_job {
            let paint = h.vehicle_paint(v);
            with(|s| {
                s.paints.insert(v, paint);
            });
        }
        for (model, pos, heading) in requests {
            Self::shared_car(h, model, pos, heading);
        }
        for (slot, id, model, pos, heading) in shares {
            Self::shared_car_for(h, slot, id, model, pos, heading);
        }
        let out = with(|s| std::mem::take(&mut s.carpool.out));
        for o in out {
            match o {
                ShareOut::Share { id, model, pos, heading } => {
                    h.log(&format!("Altify MP: sharing our trainer car {model:016x} as #{id} at {pos:?}"));
                    c.request(crate::proto::Request::ShareCar { id, model, pos, heading })
                }
                ShareOut::Gone(id) => {
                    h.log(&format!("Altify MP: our shared car #{id} is gone, in use or removed: withdrawn"));
                    c.request(crate::proto::Request::UnshareCar { id })
                }
            }
        }
        for (slot, id) in gone {
            c.shared_car_gone(slot, id);
        }
        self.mirror_extras(h);
        self.puppets(h, now);
        self.skin_probe(h);
        if now.duration_since(self.last_redraw) >= REDRAW_EVERY {
            self.last_redraw = now;
            h.request_redraw();
        }
    }

    fn command(&mut self, h: &Host, c: Cmd) {
        match c {
            Cmd::Host(pass) | Cmd::Join(pass, _) if self.client.is_some() => {
                let _ = pass;
                say(h, "already in a world: /leave first");
            }
            Cmd::Host(pass) => {
                self.rejoin = None;
                self.joined_with = None;
                let cfg = net_config(h);
                match Client::host(&pass, &my_name(h), crate::DEFAULT_MODEL, &cfg, lan_port(h)) {
                    Ok(c) => {
                        let id = c.node_id();
                        say(h, &format!("hosting. Friends type /join with the same pass. UDP port {} (LAN probe {}), node {}", c.local_port(), lan_port(h), &id[..12.min(id.len())]));
                        if cfg.lan_only() {
                            say(h, "LAN / VPN only mode: relay and lookups are off in the settings");
                        }
                        self.start(h, c, Role::Host);
                    }
                    Err(e) => say(h, &format!("could not host: {e}")),
                }
            }
            Cmd::Join(pass, addr) => {
                say(h, "looking for the host...");
                self.rejoin = None;
                self.party = 0;
                self.join(h, &pass, addr);
            }
            Cmd::Leave => {
                if self.client.is_some() {
                    let (host, others) = with(|s| (s.role == Some(Role::Host), s.players.len()));
                    say(h, &match (host, others) {
                        (true, 0) => "closed your world".to_string(),
                        (true, n) => format!("closed your world ({n} {} sent home)", if n == 1 { "player" } else { "players" }),
                        _ => "left the world".to_string(),
                    });
                    self.end(h);
                } else if self.rejoin.take().is_some() {
                    say(h, "stopped trying to rejoin");
                } else {
                    say(h, "not in a world");
                }
                self.joined_with = None;
            }
            Cmd::Say(text) => match self.client.as_mut() {
                Some(c) => match c.chat(&text) {
                    Ok(()) => {
                        let name = c.session().name().to_string();
                        with(|s| push_chat(s, &name, &text))
                    }
                    Err(e) => say(h, &format!("not sent: {e}")),
                },
                None => say(h, "not in a world (/host <pass> or /join <pass>)"),
            },
            Cmd::Skin(model) => {
                self.skin_chosen = true;
                self.skin(h, &model)
            }
            Cmd::Kick(name) => match self.client.as_mut() {
                Some(c) => say(h, &c.kick(&name).unwrap_or_else(|e| e)),
                None => say(h, "not in a world"),
            },
            Cmd::Emote(name) => {
                if let Some(c) = self.client.as_mut()
                    && let Err(e) = c.set_anim(&name)
                {
                    say(h, &e);
                }
            }
            Cmd::DevNote(text) => {
                if self.client.is_none() {
                    return say(h, "not in a world");
                }
                self.dev_id = self.dev_id.wrapping_add(1);
                if self.dev_out.push(crate::proto::DEV_ALL, crate::proto::DevKind::Note, self.dev_id, &text) {
                    let (name, me) = with(|s| (s.my_name.clone(), s.me.unwrap_or(0)));
                    dev_log(&crate::devlink::log_entry(&crate::devlink::utc_stamp(std::time::SystemTime::now()), &format!("{name} (you)"), me, Some(&own_build()), crate::proto::DevKind::Note, (0, 1), &text));
                    say(h, "[dev] note sent and saved");
                } else {
                    say(h, "[dev] too much waiting to go out: not sent");
                }
            }
            Cmd::DevDiag => {
                if self.client.is_none() {
                    return say(h, "not in a world");
                }
                self.dev_id = self.dev_id.wrapping_add(1);
                self.dev_out.push(crate::proto::DEV_ALL, crate::proto::DevKind::Ask, self.dev_id, "");
                // our own snapshot beside theirs, for comparing
                let dropped = (self.client.as_ref().map_or(0, |c| c.session().dev_dropped), self.dev_out.dropped);
                let text = diag_text(h, dropped);
                let (name, me) = with(|s| (s.my_name.clone(), s.me.unwrap_or(0)));
                dev_log(&crate::devlink::log_entry(&crate::devlink::utc_stamp(std::time::SystemTime::now()), &format!("{name} (you)"), me, Some(&own_build()), crate::proto::DevKind::Diag, (0, 1), &text));
            }
            Cmd::Car(model) => {
                let Some(c) = self.client.as_mut() else { return say(h, "not in a world") };
                let own = with(|s| s.own);
                let Some(o) = own else { return };
                let Some(model) = model.or(Some(o.vehicle).filter(|&m| m != 0)) else {
                    return say(h, "/mpcar <model key>, or get in a car first");
                };
                // 5 m ahead of us
                let d = o.heading.to_radians();
                let mut pos = [o.pos[0] - d.sin() * 5.0, o.pos[1] + d.cos() * 5.0, o.pos[2] + 0.5];
                // on our ground there (loaded here; the host's world may not have it loaded)
                if let Some(g) = h.ground_z(pos[0], pos[1], o.pos[2] + 2.0).filter(|g| (g - o.pos[2]).abs() < 10.0) {
                    pos[2] = g + 0.5;
                }
                if c.session().role == Role::Host {
                    Self::shared_car(h, model, pos, o.heading);
                } else {
                    c.request(crate::proto::Request::SpawnCar { model, pos, heading: o.heading });
                    say(h, "asked the host for the car");
                }
            }
            Cmd::Anim(name) => {
                if let Some(c) = self.client.as_mut()
                    && let Err(e) = c.set_anim(&name)
                {
                    say(h, &e);
                }
                // the same `act` list the puppets play from
                let r = if name.is_empty() { h.run_line(LINE_CHAT, "stop") } else { h.run_line(LINE_DEVCMD, &format!("act {name}")) };
                if !r.is_empty() {
                    say(h, &r);
                }
            }
        }
    }

    /// Dials the world with that pass (blocks for the LAN probe, about 2 s).
    fn join(&mut self, h: &Host, pass: &str, addr: Option<std::net::SocketAddr>) {
        let cfg = net_config(h);
        match Client::join(pass, &my_name(h), crate::DEFAULT_MODEL, &cfg, lan_port(h), addr) {
            Ok(c) => {
                say(h, &format!("connecting ({})", c.found_by));
                self.joined_with = Some((pass.to_string(), addr));
                self.start(h, c, Role::Joiner);
            }
            Err(e) => {
                say(h, &format!("could not join: {e}"));
                self.rejoin_or_give_up(h, Instant::now());
            }
        }
    }

    /// The session ended on its own: say why in the player's terms, clean up, and for a joiner
    /// whose host dropped off the network, try to get back in.
    fn closed(&mut self, h: &Host, why: &str, role: Role, now: Instant) {
        let lost = role == Role::Joiner && (why.contains("went quiet") || why.starts_with("the host left") || why.starts_with("could not reach") || why.starts_with("no host") || why.contains("timed out"));
        let was_in = std::mem::take(&mut self.was_ready);
        // the player is told first: ending can wait on the game (deleting puppets), and a stalled
        // game must not swallow the reason
        if was_in && lost && self.joined_with.is_some() {
            say(h, &format!("lost the host ({why}): trying to rejoin, /leave to stop"));
            self.rejoin = Some((now + REJOIN_EVERY, 1));
        } else if self.rejoin.is_some() {
            // a rejoin try that did not get in
            self.rejoin_or_give_up(h, now);
        } else if was_in {
            say(h, &format!("disconnected: {why}"));
            self.joined_with = None;
        } else {
            say(h, &format!("could not {}: {why}", if role == Role::Host { "host" } else { "join" }));
            self.joined_with = None;
        }
        self.end(h);
    }

    fn rejoin_or_give_up(&mut self, h: &Host, now: Instant) {
        match self.rejoin {
            Some((_, n)) if n < REJOIN_TRIES => self.rejoin = Some((now + REJOIN_EVERY, n + 1)),
            Some(_) => {
                self.rejoin = None;
                self.joined_with = None;
                say(h, "could not rejoin: the host is gone. /join <pass> when it is back");
            }
            None => {}
        }
    }

    /// Out of a world after the host dropped: the next try when it is due.
    fn try_rejoin(&mut self, h: &Host, now: Instant) {
        let Some((at, n)) = self.rejoin else { return };
        if now < at {
            return;
        }
        let Some((pass, addr)) = self.joined_with.clone() else {
            self.rejoin = None;
            return;
        };
        say(h, &format!("rejoining ({n} of {REJOIN_TRIES})..."));
        // far ahead: the try itself reports back through `closed` or `Ready`
        self.rejoin = Some((now + Duration::from_secs(3600), n));
        self.join(h, &pass, addr);
    }

    fn start(&mut self, h: &Host, c: Client, role: Role) {
        self.room = c.session().room();
        let found = c.found_by;
        let name = c.session().name().to_string();
        self.client = Some(c);
        self.was_ready = false;
        JOINED.store(role == Role::Joiner, Ordering::Relaxed);
        SNAP_LOG.store(h.setting("snap_log").is_some_and(|v| v.trim() == "1"), Ordering::Relaxed);
        SHOT_GAP_MS.store(shot_gap_setting(h.setting("shot_gap_ms").as_deref()), Ordering::Relaxed);
        ARMED_RULE.store(armed_rule_setting(h.setting("armed_rule").as_deref()), Ordering::Relaxed);
        with(|s| {
            s.role = Some(role);
            s.my_name = name;
            s.found_by = found;
            s.status = if role == Role::Host { "hosting".into() } else { "joining".into() };
        });
        // a HUD layer: drawn over the game only where we show something
        h.overlay_layer(OVERLAY_HUD);
        // the skin we used last time in this world (else our real model is sent)
        self.skin_chosen = false;
        self.sent_model = 0;
        if let Some(m) = h.setting(&skin_key(&self.room)).filter(|m| crate::proto::ident_ok(m)) {
            self.skin_chosen = true;
            self.skin(h, &m);
        }
    }

    fn end(&mut self, h: &Host) {
        if let Some(mut c) = self.client.take() {
            c.leave();
        }
        self.dev_out.clear();
        self.dev_answered.clear();
        self.dev_builds.clear();
        JOINED.store(false, Ordering::Relaxed);
        with(|s| {
            s.role = None;
            s.me = None;
            s.status.clear();
            let gone: Vec<[u64; 2]> = s.players.values().flat_map(|r| [r.puppet, r.car]).chain(s.mirrors.values().map(|m| m.puppet)).filter_map(|p| if let Puppet::Live(e) = p { Some(e) } else { None }).collect();
            s.to_delete.extend(gone);
            s.to_delete.append(&mut s.shared_cars);
            s.players.clear();
            s.mirrors.clear();
            s.world = None;
            s.world_applied = None;
            s.snapshot = None;
            s.typing = None;
            s.paths.clear();
            s.veh_handles.clear();
            s.paints.clear();
            s.hits_out.clear();
            s.car_requests.clear();
            s.carpool = CarShare::default();
            s.pending_hurt = 0;
            s.snap_remotes = false;
            s.host_pause_open = false;
            s.host_pause_key_down = false;
            clear_local_respawn(s);
            s.test_hurt = None;
            s.test_boom = None;
            s.list_until = None;
            if let Some(c) = s.cam.as_mut() {
                c.off = true;
            }
        });
        self.cleanup_puppets(h);
        h.overlay_layer(OVERLAY_HIDDEN);
    }

    /// Deletes what is queued for deletion (blocking host calls: worker only).
    pub fn cleanup_puppets(&mut self, h: &Host) {
        // each delete waits for the script thread: while the game runs no scripts they stay
        // queued (and go once it runs again), so the worker and the network never stall on them
        if scripts_stopped(*TICK_SEEN.lock().unwrap_or_else(|p| p.into_inner()), Instant::now()) {
            return;
        }
        let del = with(|s| {
            // never the car we sit in (a mirrored or shared one whose world just went): the game
            // would take the seat from under the player. It goes once we are out of it.
            let mine = s.own_vehicle;
            let mut del = std::mem::take(&mut s.to_delete);
            del.append(&mut s.kept);
            if mine[0] != 0 {
                del.retain(|e| {
                    let keep = *e == mine;
                    if keep {
                        s.kept.push(*e);
                    }
                    !keep
                });
            }
            del
        });
        for e in del {
            h.delete_entity(e);
        }
    }

    fn event(&mut self, h: &Host, e: Event) {
        let now = Instant::now();
        let t = secs(epoch(), now);
        // chat lines are said after the lock is let go (the script thread waits on it every frame)
        let mut lines: Vec<String> = Vec::new();
        let ready = matches!(e, Event::Ready { .. });
        let e = match e {
            Event::Dev { name, dev } => return self.dev_event(h, &name, dev, now),
            e => e,
        };
        // the build line, once each way: a joiner to everyone when it is in, the host to a newcomer
        if DEVLINK.load(Ordering::Relaxed) {
            let host = with(|s| s.role) == Some(Role::Host);
            match &e {
                Event::Ready { .. } if !host => {
                    self.dev_out.push(crate::proto::DEV_ALL, crate::proto::DevKind::Build, 0, &own_build());
                }
                Event::Joined(r) if host => {
                    self.dev_out.push(r.slot, crate::proto::DevKind::Build, 0, &own_build());
                }
                Event::Left { slot, .. } => {
                    self.dev_builds.remove(slot);
                    self.dev_answered.remove(slot);
                }
                _ => {}
            }
        }
        with(|s| match e {
            Event::Ready { slot } => {
                s.me = Some(slot);
                s.status = if s.role == Some(Role::Host) { "hosting".into() } else { "in the world".into() };
            }
            Event::Joined(r) => {
                // the roster a joiner gets on the way in is not news
                if s.me.is_some() {
                    lines.push(format!("{} joined ({} in the world)", r.name, s.players.len() + 2));
                }
                s.players.insert(r.slot, Remote::new(r.name, r.model));
            }
            Event::Left { slot, name } => {
                lines.push(format!("{name} left"));
                if let Some(r) = s.players.remove(&slot) {
                    for p in [r.puppet, r.car] {
                        if let Puppet::Live(e) = p {
                            s.to_delete.push(e);
                        }
                    }
                }
                let gone: Vec<((u8, u16), [u64; 2])> = s.carpool.peers.iter().filter(|((owner, _), _)| *owner == slot).map(|(k, v)| (*k, *v)).collect();
                for (key, car) in gone {
                    s.carpool.peers.remove(&key);
                    s.carpool.owners.remove(&car);
                    s.shared_cars.retain(|v| *v != car);
                    s.to_delete.push(car);
                }
                // a car request from the player that just left must not make a host car
                s.carpool.requests.retain(|(owner, ..)| *owner != slot);
            }
            Event::Chat { name, text, .. } => {
                lines.push(format!("{name}: {text}"));
                push_chat(s, &name, &text);
            }
            Event::Skin { slot, model } => {
                if let Some(r) = s.players.get_mut(&slot) {
                    r.model = model;
                }
            }
            Event::Anim { slot, name } => {
                if let Some(r) = s.players.get_mut(&slot) {
                    r.anim = name;
                }
            }
            Event::State { slot, state } => {
                if let Some(r) = s.players.get_mut(&slot) {
                    r.track.push(t, state.t, pose(&state));
                    r.last = Some(state);
                }
            }
            Event::World { hour, minute, second, weather } => s.world = Some((hour, minute, second, weather)),
            Event::Peds(sent, v) => {
                for p in v.into_iter().filter(|p| mirror_ped_ok(p.model)) {
                    let m = s.mirrors.entry((false, p.id)).or_insert_with(|| Mirror::new(false, p.model, now));
                    s.mirror_cost.deletes += u64::from(mirror_update(m, p.model, t, sent, Pose { pos: p.pos, heading: p.heading, vel: p.vel }, now, &mut s.to_delete));
                }
            }
            Event::Vehs(sent, v) => {
                for p in v {
                    let m = s.mirrors.entry((true, p.id)).or_insert_with(|| Mirror::new(true, p.model, now));
                    s.mirror_cost.deletes += u64::from(mirror_update(m, p.model, t, sent, Pose { pos: p.pos, heading: p.heading, vel: p.vel }, now, &mut s.to_delete));
                    if m.paint != p.colour[0] {
                        m.paint = p.colour[0];
                        m.painted = false;
                    }
                    m.driver = p.driver;
                }
            }
            Event::Interest { peds, vehs } => {
                // what is still in our interest is still there, even if it did not move; the rest
                // left it and goes now
                let mask = crate::mirror::Mask { peds, vehs };
                let out: Vec<(bool, u16)> = s.mirrors.keys().filter(|k| !mask.has(crate::mirror::Key { veh: k.0, id: k.1 })).copied().collect();
                for k in out {
                    if let Some(Mirror { puppet: Puppet::Live(e), .. }) = s.mirrors.remove(&k) {
                        s.to_delete.push(e);
                        s.mirror_cost.deletes += 1;
                    }
                }
                s.mirrors.values_mut().for_each(|m| m.seen = now);
            }
            Event::Request { slot, req: crate::proto::Request::SpawnCar { model, pos, heading } } => {
                lines.push(format!("{} asked for a car", s.players.get(&slot).map_or("someone", |r| r.name.as_str())));
                // a few waiting at most (each is a spawn on the worker)
                if s.car_requests.len() < SHARED_CARS {
                    s.car_requests.push((model, pos, heading));
                }
            }
            Event::ShareCar { slot, id, model, pos, heading } => {
                // The host makes one local copy. The owner already has its own car; the mirror
                // leaves the host's copy out for that owner only. A repeated request for the
                // same id is the same car.
                // At most MAX_LOCAL per player here too: one player cannot push everyone else's
                // shared cars out of the host's SHARED_CARS.
                host_take_share(s, slot, id, model, pos, heading);

            }
            Event::UnshareCar { slot, id } => {
                // The owner can enter before the worker made the copy: drop the request too, or
                // a ghost car appears after it is gone.
                s.carpool.requests.retain(|(owner, queued, ..)| !(*owner == slot && *queued == id));
                if let Some(car) = s.carpool.peers.remove(&(slot, id)) {
                    s.carpool.owners.remove(&car);
                    s.shared_cars.retain(|v| *v != car);
                    s.to_delete.push(car);
                }
            }
            Event::Request { req: crate::proto::Request::ShareCar { .. } | crate::proto::Request::UnshareCar { .. }, .. } => {}
            Event::SharedCarGone { id } => {
                // The host's copy is gone (destroyed there, or pushed out by its cap). The player's
                // own car is theirs: it stays, and it is no longer shared (not shared again either,
                // or the host's cap would push it straight back out).
                joiner_share_gone(s, id);

            }
            Event::Look { slot, look } => {
                if let Some(r) = s.players.get_mut(&slot) {
                    r.look = look;
                }
            }
            Event::Hurt { by, amount, .. } => {
                s.pending_hurt += u32::from(amount);
                let _ = by;
            }
            Event::Note(n) => h.log(&n),
            Event::Notice(n) => lines.push(n),
            // handled above (dev_event)
            Event::Dev { .. } | Event::Closed(_) => {}
        });
        if ready && with(|s| s.role) == Some(Role::Joiner) {
            let (host, n) = with(|s| (s.players.get(&0).map(|r| r.name.clone()), s.players.len() + 1));
            lines.push(match host {
                Some(name) => format!("joined {name}'s world ({n} players). Y to chat, /players for the list, /leave to go"),
                None => "joined the world".into(),
            });
        }
        for l in lines {
            say(h, &l);
        }
    }

    /// A dev link text for us. Written to the log and said in one chat line; never run, never read
    /// as a command. The only answer is our own snapshot to an `Ask`, at most once per asker in
    /// ANSWER_EVERY, whatever the ask said.
    fn dev_event(&mut self, h: &Host, name: &str, dev: crate::proto::Dev, now: Instant) {
        use crate::devlink::{ANSWER_EVERY, CHAT_MAX, log_entry, sanitize_line, utc_stamp};
        use crate::proto::DevKind;
        if !DEVLINK.load(Ordering::Relaxed) || with(|s| s.role.is_none()) {
            return;
        }
        let stamp = utc_stamp(std::time::SystemTime::now());
        let build = self.dev_builds.get(&dev.from).cloned();
        if dev.kind == DevKind::Build {
            let text = sanitize_line(&dev.text, 120);
            dev_log(&log_entry(&stamp, name, dev.from, Some(&text), dev.kind, (dev.part, dev.parts), &dev.text));
            let ours = own_build();
            if text != ours {
                say(h, &sanitize_line(&format!("[dev] {name} runs {text} (you run {ours})"), CHAT_MAX + 80));
            }
            self.dev_builds.insert(dev.from, text);
            return;
        }
        dev_log(&log_entry(&stamp, name, dev.from, build.as_deref(), dev.kind, (dev.part, dev.parts), &dev.text));
        match dev.kind {
            DevKind::Note => {
                let line = sanitize_line(&dev.text.replace('\n', " / "), CHAT_MAX);
                with(|s| push_chat(s, &format!("[dev] {}", sanitize_line(name, 32)), &line));
                say(h, &format!("[dev] {}: {line}", sanitize_line(name, 32)));
            }
            DevKind::Diag => {
                if dev.part + 1 == dev.parts {
                    say(h, &format!("[dev] diag from {} saved", sanitize_line(name, 32)));
                }
            }
            DevKind::Ask => {
                if self.dev_answered.get(&dev.from).is_some_and(|t| now.duration_since(*t) < ANSWER_EVERY) {
                    return;
                }
                self.dev_answered.insert(dev.from, now);
                let dropped = (self.client.as_ref().map_or(0, |c| c.session().dev_dropped), self.dev_out.dropped);
                let text = diag_text(h, dropped);
                self.dev_id = self.dev_id.wrapping_add(1);
                self.dev_out.push(dev.from, DevKind::Diag, self.dev_id, &text);
            }
            DevKind::Build => {}
        }
    }

    /// Spawns and despawns puppets, at most a couple per step (each spawn blocks for a while).
    fn puppets(&mut self, h: &Host, now: Instant) {
        // players first
        let own = with(|s| s.own_model_key);
        let jason = jason_key(h, own);
        let want = with(|s| {
            let fallback = jason;
            s.players.iter().find_map(|(slot, r)| {
                let needs = match r.puppet {
                    Puppet::None => true,
                    // a skin that did not spawn is tried again later, another skin at once
                    Puppet::Failed(t) => now.duration_since(t) > RESPAWN_AFTER || r.puppet_model != r.model,
                    Puppet::Live(_) => r.puppet_model != r.model,
                };
                let p = r.track.newest()?.1;
                needs.then(|| (*slot, r.model.clone(), p, fallback, r.puppet))
            })
        });
        if let Some((slot, model, p, fallback, old)) = want {
            if let Puppet::Live(e) = old {
                // not placed any more before it goes
                with(|s| {
                    if let Some(r) = s.players.get_mut(&slot) {
                        r.puppet = Puppet::None;
                    }
                });
                h.delete_entity(e);
            }
            // "jason" is Jason's story model (or the jason_key setting); anything that fails to
            // spawn falls back to the neutral person
            // Jason is a story character, heavy for the game (the trainer allows 5 near at once;
            // 7 at once crashed the game in a soak): past MAX_STORY_PUPPETS, the neutral person
            let jasons = with(|s| s.players.iter().filter(|(k, r)| **k != slot && matches!(r.puppet, Puppet::Live(_)) && is_story(&r.puppet_model)).count());
            // the `story_puppets` setting overrides the cap (crash tests)
            let cap = h.setting("story_puppets").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(MAX_STORY_PUPPETS);
            let name = match model.as_str() {
                crate::DEFAULT_MODEL if jasons < cap => jason_model(h),
                m if is_story(m) && jasons >= cap => format!("{NEUTRAL_KEY:016x}"),
                _ => model.clone(),
            };
            if let Some(e) = with(|s| room_for_a_player(s, now)) {
                h.delete_entity(e);
            }
            let mut got = h.spawn_ped(&name, p.pos, p.heading);
            if got.is_err() && fallback != 0 {
                got = h.spawn_ped(&format!("{fallback:016x}"), p.pos, p.heading);
            }
            let spare = with(|s| match s.players.get_mut(&slot) {
                Some(r) => {
                    r.puppet = got.map_or(Puppet::Failed(now), Puppet::Live);
                    r.puppet_model = model.clone();
                    // a new body: everything it wears, holds and does is given again
                    r.anim_applied.clear();
                    r.outfit_applied = 0;
                    r.look_applied.clear();
                    r.weapon_applied = None;
                    r.aim_applied = None;
                    r.aim_since = None;
                    r.seated_in = None;
                    r.leaving = None;
                    r.health_base = None;
                    r.killed = false;
                    r.walk = Walk { snaps: r.walk.snaps, lifts: r.walk.lifts, worst: r.walk.worst, paced_by: r.walk.paced_by, ..Walk::default() };
                    None
                }
                None => got.ok(), // left meanwhile
            });
            if let Some(e) = spare {
                h.delete_entity(e);
            }
        }
        // player vehicles: a vehicle puppet while the player drives, gone when they get out
        let car = with(|s| {
            s.players.iter_mut().find_map(|(slot, r)| {
                let want = r.last.map_or(0, |l| if l.ride != 0 { 0 } else { l.vehicle });
                // same model: nothing to do, unless the last spawn failed (far teleport, area not
                // loaded yet): then try again, or the car stays invisible until the model changes
                let retry = matches!(r.car, Puppet::Failed(t) if now.duration_since(t) >= RESPAWN_AFTER);
                if want == r.car_model && !(retry && want != 0) {
                    return None;
                }
                if matches!(r.car, Puppet::Failed(t) if now.duration_since(t) < RESPAWN_AFTER) {
                    return None;
                }
                let old = std::mem::replace(&mut r.car, Puppet::None);
                r.car_model = want;
                r.car_smooth.reset();
                Some((*slot, want, r.track.newest().map(|t| t.1), old))
            })
        });
        if let Some((slot, model, pose, old)) = car {
            if let Puppet::Live(e) = old {
                h.delete_entity(e);
            }
            if model != 0
                && let Some(p) = pose
            {
                if let Some(e) = with(|s| room_for_a_player(s, now)) {
                    h.delete_entity(e);
                }
                let got = own_vehicle_spawn(|| h.spawn_vehicle(model, p.pos, p.heading));
                if let Err(e) = got {
                    h.log(&format!("error: car puppet {model:x} for player {slot} could not spawn ({e}), trying again"));
                }
                let spare = with(|s| match s.players.get_mut(&slot) {
                    Some(r) if r.car_model == model => {
                        r.car = got.map_or(Puppet::Failed(now), Puppet::Live);
                        None
                    }
                    _ => got.ok(),
                });
                if let Some(e) = spare {
                    h.delete_entity(e);
                }
            } else if model != 0 {
                // no position yet: try again shortly instead of never
                with(|s| {
                    if let Some(r) = s.players.get_mut(&slot)
                        && r.car_model == model
                    {
                        r.car = Puppet::Failed(now);
                    }
                });
            }
        }
        // riders: seat the puppet in our copy of the car its player rides; off again on foot
        let ride = with(|s| {
            let host = s.role == Some(Role::Host);
            let handles = s.veh_handles.clone();
            let cars: HashMap<u16, [u64; 2]> = s.mirrors.iter().filter(|(k, _)| k.0).filter_map(|(k, m)| if let Puppet::Live(h) = m.puppet { Some((k.1, h)) } else { None }).collect();
            s.players.values_mut().find_map(|r| {
                let Puppet::Live(e) = r.puppet else { return None };
                let want = r.last.map(|l| (l.ride, l.seat)).filter(|w| w.0 != 0);
                match want {
                    Some((ride, seat)) => {
                        let id = ride - 1;
                        let car = if host { handles.get(&id).copied() } else { cars.get(&id).copied() }?;
                        // also seated again when our copy of that car was made anew
                        if r.seated_in == Some((ride, seat, car)) {
                            return None;
                        }
                        r.seated_in = Some((ride, seat, car));
                        Some((e, Some((car, seat))))
                    }
                    None if r.seated_in.is_none() => None,
                    None => {
                        // got out: the puppet climbs out through the door (the game's leave task)
                        r.seated_in = None;
                        r.leaving = Some(now);
                        Some((e, None))
                    }
                }
            })
        });
        match ride {
            Some((e, Some((car, seat)))) => {
                h.ped_seat(e, car, i32::from(seat));
            }
            Some((e, None)) => {
                h.ped_leave(e);
            }
            None => {}
        }
        // weapons: a puppet holds what its player holds
        let arm = with(|s| {
            s.players.values_mut().find_map(|r| match (r.puppet, r.last.map(|l| l.weapon)) {
                (Puppet::Live(e), Some(w)) if Some(w) != r.weapon_applied => {
                    r.weapon_applied = Some(w);
                    Some((e, w))
                }
                _ => None,
            })
        });
        if let Some((e, w)) = arm {
            h.ped_weapon(e, w);
        }
        // looks: a puppet gets its player's sizes and clothes (one per step, it blocks a while)
        let look = with(|s| {
            s.players.values_mut().find_map(|r| match r.puppet {
                Puppet::Live(e) if !r.look.is_empty() && r.look != r.look_applied => {
                    r.look_applied = r.look.clone();
                    Some((e, puppet_look(&r.look, is_story(&r.puppet_model))))
                }
                _ => None,
            })
        });
        if let Some((e, l)) = look {
            h.ped_look(e, &l);
        }
        // outfits: a puppet wears what its player wears (one change per step, it blocks a while)
        let dress = with(|s| {
            s.players.values_mut().find_map(|r| match (r.puppet, r.last.map_or(0, |l| l.outfit)) {
                (Puppet::Live(e), o) if o != 0 && o != r.outfit_applied => {
                    r.outfit_applied = o;
                    Some((e, o))
                }
                _ => None,
            })
        });
        if let Some((e, o)) = dress {
            h.ped_outfit(e, o);
        }
        // actions on player puppets
        let act = with(|s| s.players.values_mut().find_map(|r| if let (Puppet::Live(e), true) = (r.puppet, r.anim != r.anim_applied) { r.anim_applied = r.anim.clone(); Some((e, r.anim.clone())) } else { None }));
        if let Some((e, name)) = act {
            h.ped_action(e, &name);
        }
        // mirrored world (joiners): drop the stale, make one new
        let (stale, make) = with(|s| {
            let gone: Vec<(bool, u16)> = s.mirrors.iter().filter(|m| now.duration_since(m.1.seen) > MIRROR_GONE).map(|m| *m.0).collect();
            let mut stale = Vec::new();
            for k in gone {
                if let Some(Mirror { puppet: Puppet::Live(e), .. }) = s.mirrors.remove(&k) {
                    stale.push(e);
                }
            }
            s.mirror_cost.deletes += stale.len() as u64;
            // one that did not spawn, or that the game took away, is tried again after a while
            let due = |p: Puppet| match p {
                Puppet::None => true,
                Puppet::Failed(t) => now.duration_since(t) > 2 * RESPAWN_AFTER,
                Puppet::Live(_) => false,
            };
            let make = s.mirrors.iter().find(|m| due(m.1.puppet)).and_then(|(k, m)| Some((*k, m.vehicle, m.model, m.track.newest()?.1)));
            (stale, make)
        });
        for e in stale {
            h.delete_entity(e);
        }
        // the trainer gives a plugin at most TRAINER_ENTITY_CAP people and cars together: the
        // mirrored world never takes the room the players' own puppets and cars need
        let make = make.filter(|_| with(|s| mirror_has_room(owned_entities(s), player_reserve(s))));
        if let Some((k, vehicle, model, p)) = make {
            let got = if vehicle {
                own_vehicle_spawn(|| h.spawn_vehicle(model, p.pos, p.heading))
            } else {
                h.spawn_ped(&format!("{model:016x}"), p.pos, p.heading)
            };
            let spare = with(|s| {
                s.mirror_cost.spawns += 1;
                match s.mirrors.get_mut(&k) {
                    Some(m) => {
                        m.puppet = got.map_or(Puppet::Failed(now), Puppet::Live);
                        None
                    }
                    None => got.ok(),
                }
            });
            if let Some(e) = spare {
                h.delete_entity(e);
            }
        }
        self.cleanup_puppets(h);
    }

    /// Host: a car in our world for everyone (an /mpcar request). At most SHARED_CARS kept.
    fn shared_car(h: &Host, model: u64, pos: [f32; 3], heading: f32) {
        match h.spawn_vehicle(model, pos, heading) {
            Ok(v) => {
                let old = with(|s| {
                    s.shared_cars.push(v);
                    (s.shared_cars.len() > SHARED_CARS).then(|| s.shared_cars.remove(0))
                });
                if let Some(o) = old {
                    let owner = with(|s| forget_shared(s, o));
                    if let Some((slot, id)) = owner {
                        with(|s| s.carpool.gone.push((slot, id)));
                    }
                    h.delete_entity(o);
                }
                say(h, "a shared car is in the world");
            }
            Err(_) => say(h, &format!("no car from {model:016x}")),
        }
    }

    /// Host: one joiner made a car. Keep one local copy under (owner, id), and let the mirror
    /// send it to everyone else. A repeated id moves the same copy instead of making another.
    fn shared_car_for(h: &Host, slot: u8, id: u16, model: u64, pos: [f32; 3], heading: f32) {
        // One share id is one car. A repeated message is not a second car and is not moved from
        // the worker thread (`place_entity` is script-thread only).
        if with(|s| s.carpool.peers.contains_key(&(slot, id))) {
            return;
        }
        match h.spawn_vehicle(model, pos, heading) {
            Ok(v) => {
                let old = with(|s| {
                    s.shared_cars.push(v);
                    s.carpool.peers.insert((slot, id), v);
                    s.carpool.owners.insert(v, slot);
                    (s.shared_cars.len() > SHARED_CARS).then(|| s.shared_cars.remove(0))
                });
                if let Some(o) = old {
                    let owner = with(|s| forget_shared(s, o));
                    if let Some((slot, id)) = owner {
                        with(|s| s.carpool.gone.push((slot, id)));
                    }
                    h.delete_entity(o);
                }
                h.log(&format!("Altify MP: made a copy of #{slot}'s car {model:016x} (share #{id})"));
            }
            Err(_) => h.log(&format!("error: shared car {model:016x} from #{slot} could not spawn")),
        }
    }

    /// Joiner: paints the mirrored cars like the host's, and seats the mirrored drivers.
    fn mirror_extras(&mut self, h: &Host) {
        let (paint, seat) = with(|s| {
            let paint = s.mirrors.iter_mut().find_map(|(_, m)| match m.puppet {
                Puppet::Live(e) if m.vehicle && m.paint != 0 && !m.painted => {
                    m.painted = true;
                    Some((e, m.paint))
                }
                _ => None,
            });
            let pairs: Vec<(u16, [u64; 2])> = s.mirrors.iter().filter(|(k, m)| k.0 && m.driver != NO_DRIVER).filter_map(|(_, m)| if let Puppet::Live(v) = m.puppet { Some((m.driver, v)) } else { None }).collect();
            let seat = pairs.into_iter().find_map(|(d, v)| {
                let m = s.mirrors.get_mut(&(false, d))?;
                match m.puppet {
                    Puppet::Live(p) if !m.seated => {
                        m.seated = true;
                        Some((p, v))
                    }
                    _ => None,
                }
            });
            (paint, seat)
        });
        if let Some((e, paint)) = paint {
            h.set_vehicle_paint(e, paint);
        }
        if let Some((p, v)) = seat {
            h.ped_seat(p, v, -1);
        }
    }

    // ---- skins ----

    fn skin(&mut self, h: &Host, model: &str) {
        let model = model.trim().to_ascii_lowercase();
        if !crate::proto::ident_ok(&model) || model.len() > crate::proto::MAX_MODEL {
            say(h, "a model id is letters, digits and _ (a ped-models name, or a 16 digit key)");
            return;
        }
        if let Some(c) = self.client.as_mut() {
            let _ = c.set_skin(&model);
            if !self.room.is_empty() {
                h.set_setting(&skin_key(&self.room), &model);
            }
        }
        // our own body: Play-as needs the model key ("jason": his story model)
        let body = if model == crate::DEFAULT_MODEL { jason_model(h) } else { model.clone() };
        if body.len() == 16 && body.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = h.run_line(LINE_DEVCMD, &format!("playas {body} {model}"));
            say(h, &r);
        } else {
            let model = body;
            // a name: make a hidden probe ped, the tick reads its model key
            let at = with(|s| s.own.map(|o| [o.pos[0], o.pos[1], o.pos[2] - 30.0]));
            match at.map(|p| h.spawn_ped(&model, p, 0.0)) {
                Some(Ok(e)) => with(|s| s.model_probe = Some((e, model.clone(), None))),
                _ => say(h, &format!("no person called {model} here")),
            }
        }
    }

    fn skin_probe(&mut self, h: &Host) {
        let done = with(|s| match &s.model_probe {
            Some((_, _, Some(_))) => s.model_probe.take(),
            _ => None,
        });
        if let Some((e, name, Some(key))) = done {
            h.delete_entity(e);
            let r = h.run_line(LINE_DEVCMD, &format!("playas {key:016x} {name}"));
            say(h, &r);
        }
    }
}

/// A sample for a mirror; whether it deleted the puppet (another model came under the id).
fn mirror_update(m: &mut Mirror, model: u64, t: f64, sent: u32, p: Pose, now: Instant, del: &mut Vec<[u64; 2]>) -> bool {
    let mut deleted = false;
    if m.model != model {
        // the host reused the id for another entity
        if let Puppet::Live(e) = m.puppet {
            del.push(e);
            deleted = true;
        }
        *m = Mirror::new(m.vehicle, model, now);
    }
    m.track.push(t, sent, p);
    m.seen = now;
    deleted
}

pub fn push_chat(s: &mut Shared, name: &str, text: &str) {
    s.chat.push_back((name.to_string(), text.to_string(), Instant::now()));
    while s.chat.len() > CHAT_KEEP {
        s.chat.pop_front();
    }
}

/// `/mphurt <slot> <amount>` (testing): damages a remote player's puppet, as a shot would.
pub fn boom_verb(rest: &str) -> String {
    let Some(slot) = rest.trim().parse::<u8>().ok() else { return "mpboom <slot> (0: your own car)".into() };
    with(|s| {
        s.test_boom = Some(slot);
        format!("blowing up the car of #{slot}")
    })
}

pub fn hurt_verb(rest: &str) -> String {
    let w: Vec<&str> = rest.split_whitespace().collect();
    let (Some(slot), Some(amount)) = (w.first().and_then(|v| v.parse::<u8>().ok()), w.get(1).and_then(|v| v.parse::<u32>().ok())) else { return "mphurt <slot> <amount>".into() };
    with(|s| {
        s.test_hurt = Some((slot, amount));
        format!("hurting #{slot} for {amount}")
    })
}

/// A peer's line in /players: the path, round trip and loss the link measured (always, 0 % too),
/// what the rate rule sees when that differs (the test settings sim_link_loss, sim_link_rtt), and
/// (host) how often the joiner gets the mirrored world.
pub fn link_text(path: &str, measured: crate::mirror::LinkInfo, seen: Option<crate::mirror::LinkInfo>, world: Option<f32>) -> String {
    if path == "connecting" {
        return path.to_string();
    }
    let mut out = format!("{path} {} ms, {:.1} % lost", measured.rtt_ms, measured.loss);
    if let Some(v) = seen.filter(|v| v.rtt_ms != measured.rtt_ms || (v.loss - measured.loss).abs() >= 0.05) {
        out.push_str(&format!(" (simulated {} ms, {:.1} % lost)", v.rtt_ms, v.loss));
    }
    if let Some(w) = world {
        out.push_str(&format!(", world {w}/s"));
    }
    out
}

/// `/mpdebug`: puppets and placement.
/// Own distance over the player's, 0 with nothing measured.
fn ratio(m: (f32, f32)) -> f32 {
    if m.1 > 1.0 { m.0 / m.1 } else { 0.0 }
}

pub fn debug_text() -> String {
    with(|s| {
        let mut out = format!("own {:?} air {:?} health {:?} key {:016x} placed ok {} last err {} shared cars {} lost {} kept {} to delete {}", s.own.map(|o| o.pos), s.own_air, s.own.map(|o| o.health), s.own_model_key, s.placed.0, s.placed.1, s.shared_cars.len(), s.lost, s.kept.len(), s.to_delete.len());
        s.placed = (0, 0);
        out.push_str(&format!(
            "\n  host pause: world kept running {} (host_pause={}), held script threads {:?}, script pauses seen {}, snaps after a pause {}, pause key says menu open {}",
            PAUSE_GATE.load(Ordering::Relaxed),
            u8::from(HOST_PAUSE.load(Ordering::Relaxed)),
            PAUSE_HELD.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            s.pause_gaps,
            s.pause_snaps,
            s.host_pause_open
        ));
        for (slot, r) in &s.players {
            out.push_str(&format!("\n  #{slot} {} ride {:?} model {} puppet {:?} car {:?} {:016x} last {:?} screen {:?} walk pace {} error {:.2} worst {:.2} pace kept walk {:.2} run {:.2} snaps {} height blends {} at {:?} outfit {:08x} worn {:08x} delay {:.0} ms shots {} refused {} forgot {} owed {} shooting {} bullets {} car lurch {:.1} cm look {:?}", r.name, r.seated_in, r.model, r.puppet, r.car, r.car_model, r.last.map(|l| l.pos), r.screen, r.walk.pace, r.walk.error, r.walk.worst, ratio(r.walk.paced_by[0]), ratio(r.walk.paced_by[1]), r.walk.snaps, r.walk.lifts, r.walk.at, r.last.map_or(0, |l| l.outfit), r.outfit_applied, r.track.delay() * 1000.0, r.shots_fired, r.shots_refused, r.shots_forgot, r.shots_due, r.seen_shooting, r.seen_bullets, r.car_lurch * 100.0, r.look.chars().take(120).collect::<String>()));
        }
        s.players.values_mut().for_each(|r| r.car_lurch = 0.0);
        let live = |veh: bool| s.mirrors.values().filter(|m| m.vehicle == veh && matches!(m.puppet, Puppet::Live(_))).count();
        let failed = s.mirrors.values().filter(|m| matches!(m.puppet, Puppet::Failed(_))).count();
        let seated = s.mirrors.values().filter(|m| !m.vehicle && m.seated).count();
        let painted: Vec<String> = s.mirrors.values().filter(|m| m.vehicle && m.painted).map(|m| format!("{:08x}", m.paint)).collect();
        out.push_str(&format!("\n  seated drivers {seated}, painted cars {painted:?}"));
        out.push_str(&format!("\n  mirrors {} (peds live {}, vehicles live {}, failed {}, set on our ground {}) world from host {:?} applied {:?}", s.mirrors.len(), live(false), live(true), failed, GROUND_FIXES.load(Ordering::Relaxed), s.world, s.world_applied));
        let now = Instant::now();
        out.push_str(&format!("\n  {}", s.mirror_cost.line(now)));
        s.mirror_cost = MirrorCost { streamed: s.mirror_cost.streamed, since: Some(now), ..MirrorCost::default() };
        for line in &s.traffic {
            out.push_str(&format!("\n  bandwidth {line}"));
        }
        out
    })
}

/// `/players`.
pub fn players_text() -> String {
    with(|s| {
        s.list_until = Some(Instant::now() + LIST_FOR);
        let Some(role) = s.role else { return "not in a world (/host <pass> or /join <pass>)".into() };
        let n = s.players.len() + 1;
        let mut out = format!("{} ({}), {n} player{}", s.status, if role == Role::Host { "host" } else { s.found_by }, if n == 1 { "" } else { "s" });
        out.push_str(&format!("\n  {} (you)", s.my_name));
        for (slot, r) in &s.players {
            // a joiner's only connection is to the host: the others come through the host
            let path = if role == Role::Host { s.paths.get(slot).cloned().unwrap_or_else(|| "connecting".into()) } else if *slot == 0 { s.paths.get(&0).cloned().unwrap_or_else(|| "connecting".into()) } else { "via host".into() };
            out.push_str(&format!("\n  {} [{}] {}", r.name, r.model, path));
        }
        out
    })
}

/// `/tp` target: `query` empty picks the nearest player, else the first whose name starts with
/// it (case ignored), or failing that contains it. Players without a position yet are skipped.
pub fn pick_tp(own: Option<[f32; 3]>, players: &[(String, [f32; 3])], query: &str) -> Result<(String, [f32; 3]), String> {
    let known: Vec<&(String, [f32; 3])> = players.iter().filter(|(_, p)| p.iter().all(|c| c.is_finite())).collect();
    if known.is_empty() {
        return Err("no other player to teleport to yet".into());
    }
    let q = query.trim().trim_matches('"').to_lowercase();
    if q.is_empty() {
        let Some(me) = own else { return Ok(known[0].clone()) };
        let d = |p: &[f32; 3]| (p[0] - me[0]).hypot(p[1] - me[1]).hypot(p[2] - me[2]);
        return Ok(known.iter().min_by(|a, b| d(&a.1).total_cmp(&d(&b.1))).map(|x| (*x).clone()).expect("not empty"));
    }
    known
        .iter()
        .find(|(n, _)| n.to_lowercase().starts_with(&q))
        .or_else(|| known.iter().find(|(n, _)| n.to_lowercase().contains(&q)))
        .map(|x| (*x).clone())
        .ok_or_else(|| format!("no player called {query}"))
}

/// Where to stand beside a player at `p` (their reported position, about 1 m over their feet):
/// one of eight points 2.5 m around them whose ground, probed from just over their head down, is
/// on their own level (so not a roof or a ledge over them, nor a drop under them); their own spot
/// when none is. The height is 0.5 m over that ground. `ground(x, y, from_z)` is the probe.
pub fn tp_stand(p: [f32; 3], ground: impl Fn(f32, f32, f32) -> Option<f32>) -> [f32; 3] {
    let feet = p[2] - 1.0;
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        let (x, y) = (p[0] + 2.5 * a.cos(), p[1] + 2.5 * a.sin());
        if let Some(g) = ground(x, y, p[2] + 1.0).filter(|g| g.is_finite() && (g - feet).abs() <= 1.2) {
            return [x, y, g + 0.5];
        }
    }
    [p[0], p[1], p[2] + 0.5]
}

/// `/tp [name]`: where to go (beside the player, not inside them) and what to say. `None` when not
/// in a world, so the trainer's own /tp answers.
pub fn tp_verb(query: &str) -> Option<(String, [f32; 3], f32)> {
    let (own, players) = with(|s| {
        s.role?;
        Some((s.own.map(|o| o.pos), s.players.values().filter_map(|r| r.last.map(|l| (r.name.clone(), l.pos))).collect::<Vec<_>>()))
    })?;
    Some(match pick_tp(own, &players, query) {
        Ok((name, p)) => {
            let away = own.map_or(0.0, |o| (p[0] - o[0]).hypot(p[1] - o[1]));
            (format!("teleporting to {name} ({away:.0} m)"), p, away)
        }
        Err(e) => (e, [f32::NAN; 3], 0.0),
    })
}

/// Unload while the script thread still runs: everything we spawned goes.
pub fn unloading(h: &Host) {
    STOP.store(true, Ordering::SeqCst);
    JOINED.store(false, Ordering::Relaxed);
    // the tick (still running) gives the weather, the clock and the test camera back
    let held = with(|s| {
        s.role = None;
        s.snap_remotes = false;
        s.host_pause_open = false;
        s.host_pause_key_down = false;
        clear_local_respawn(s);
        if let Some(c) = s.cam.as_mut() {
            c.off = true;
        }
        // and removes the player map blips, and gives the game script its pause back
        s.weather_held || s.world_saved.is_some() || s.cam.is_some() || blips_left() || pause_held()
    });
    if held && !h.on_script_thread() {
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end && (with(|s| s.weather_held || s.world_saved.is_some() || s.cam.is_some()) || blips_left() || pause_held()) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let all: Vec<[u64; 2]> = with(|s| {
        let mut v: Vec<[u64; 2]> = s.players.values().flat_map(|r| [r.puppet, r.car]).chain(s.mirrors.values().map(|m| m.puppet)).filter_map(|p| if let Puppet::Live(e) = p { Some(e) } else { None }).collect();
        v.extend(std::mem::take(&mut s.to_delete));
        v.extend(std::mem::take(&mut s.shared_cars));
        v.extend(std::mem::take(&mut s.kept));
        if let Some((e, _, _)) = s.model_probe.take() {
            v.push(e);
        }
        s.players.clear();
        s.mirrors.clear();
        v
    });
    for e in all {
        h.delete_entity(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tp_picks_the_nearest_or_the_named_player() {
        let ps = vec![("Ggfortnite99".to_string(), [100.0, 0.0, 0.0]), ("DriverBot".to_string(), [10.0, 0.0, 0.0]), ("Ghost".to_string(), [f32::NAN, 0.0, 0.0])];
        assert_eq!(pick_tp(Some([0.0; 3]), &ps, "").unwrap().0, "DriverBot");
        assert_eq!(pick_tp(Some([95.0, 0.0, 0.0]), &ps, "").unwrap().0, "Ggfortnite99");
        assert_eq!(pick_tp(None, &ps, "ggf").unwrap().0, "Ggfortnite99");
        assert_eq!(pick_tp(None, &ps, "\"bot\"").unwrap().0, "DriverBot");
        assert!(pick_tp(None, &ps, "ghost").is_err(), "a player with no position yet is skipped");
        assert!(pick_tp(None, &[], "").is_err());
    }

    #[test]
    fn the_mirrored_world_leaves_room_for_the_players_under_the_trainers_cap() {
        let now = Instant::now();
        let mut s = host_with_peers(1);
        s.role = Some(Role::Joiner);
        // 62 mirrored entities alive, the player's ped alive, its car not made yet
        for i in 0..62u16 {
            let mut m = Mirror::new(i % 2 == 0, 1, now);
            m.puppet = Puppet::Live([u64::from(i) + 1, 1]);
            s.mirrors.insert((i % 2 == 0, i), m);
        }
        s.players.get_mut(&0).unwrap().puppet = Puppet::Live([999, 1]);
        assert_eq!(owned_entities(&s), 63);
        assert_eq!(player_reserve(&s), 1);
        assert!(!mirror_has_room(owned_entities(&s), player_reserve(&s)), "the player's car keeps its place");
        assert!(room_for_a_player(&mut s, now).is_none(), "one place is still free");
        // the cap is full (a leak, a busy street): one mirror makes way for the player's car
        s.to_delete.push([5000, 1]);
        let freed = room_for_a_player(&mut s, now).expect("a mirror goes");
        assert!(freed[0] >= 1 && freed[0] <= 62);
        assert_eq!(owned_entities(&s), 63, "its place is free now");
        assert!(mirror_has_room(10, 2) && !mirror_has_room(62, 2));
    }

    #[test]
    fn tp_lands_beside_the_player_on_their_own_level() {
        let p = [100.0, 50.0, 11.0]; // feet at 10
        // flat ground: the first point around them, 0.5 m over it
        let at = tp_stand(p, |_, _, _| Some(10.0));
        assert!(((at[0] - 100.0).hypot(at[1] - 50.0) - 2.5).abs() < 0.01);
        assert_eq!(at[2], 10.5);
        // a roof east of them (the probe from over their head finds it 4 m up): another side
        let at = tp_stand(p, |x, _, from| {
            assert_eq!(from, 12.0, "probed from just over their head");
            Some(if x > 101.0 { 14.0 } else { 10.2 })
        });
        assert!(at[0] <= 101.0 && (at[2] - 10.7).abs() < 0.01, "{at:?}");
        // nothing on their level anywhere (a ledge, a drop, no answer): their own spot
        assert_eq!(tp_stand(p, |_, _, _| Some(3.0)), [100.0, 50.0, 11.5]);
        assert_eq!(tp_stand(p, |_, _, _| None), [100.0, 50.0, 11.5]);
        assert_eq!(tp_stand(p, |_, _, _| Some(f32::NAN)), [100.0, 50.0, 11.5]);
    }

    #[test]
    fn multiplayer_damage_schedules_only_lethal_respawns() {
        let now = Instant::now();
        let (remaining, respawn) = damage_respawn(100, 40, now);
        assert_eq!(remaining, 60);
        assert_eq!(respawn, None);

        let (remaining, respawn) = damage_respawn(100, 100, now);
        assert_eq!(remaining, 0);
        assert_eq!(respawn.unwrap().due, now + LOCAL_RESPAWN_DELAY);

        assert_eq!(damage_respawn(0, 100, now), (0, None));
    }

    #[test]
    fn respawn_waits_for_the_game_then_retries_and_stops() {
        let now = Instant::now();
        let pending = LocalRespawn::new(now);
        let (next, step) = local_respawn_step(Some(pending), pending.due - Duration::from_millis(1), Some(0));
        assert_eq!(next, Some(pending));
        assert_eq!(step, LocalRespawnStep::Wait);

        let (mut next, mut step) = local_respawn_step(Some(pending), pending.due, Some(0));
        assert_eq!(step, LocalRespawnStep::Revive(1));
        for attempt in 2..=LOCAL_RESPAWN_MAX_ATTEMPTS {
            let retry_at = next.unwrap().next_attempt;
            (next, step) = local_respawn_step(next, retry_at, Some(0));
            assert_eq!(step, LocalRespawnStep::Revive(attempt));
        }
        let retry_at = next.unwrap().next_attempt;
        assert_eq!(local_respawn_step(next, retry_at, Some(0)), (None, LocalRespawnStep::GiveUp));
    }

    #[derive(Default)]
    struct PauseRecorder {
        calls: Vec<(&'static str, bool)>,
        script: bool,
        game: bool,
        thread: Option<u64>,
    }

    impl PauseNatives for PauseRecorder {
        fn thread_id(&mut self) -> Option<u64> {
            self.thread
        }

        fn set_script_pausable(&mut self, pausable: bool) -> bool {
            self.calls.push(("script", pausable));
            self.script
        }

        fn set_game_paused(&mut self, paused: bool) -> bool {
            self.calls.push(("game", paused));
            self.game
        }
    }

    fn host_with_peers(peers: usize) -> Shared {
        let mut s = Shared::default();
        s.role = Some(Role::Host);
        for i in 0..peers {
            s.players.insert(i as u8, Remote::new(format!("peer {i}"), "jason".into()));
        }
        s
    }

    fn recorder() -> PauseRecorder {
        PauseRecorder { script: true, game: true, thread: Some(7), ..PauseRecorder::default() }
    }

    #[test]
    fn hosting_with_a_live_peer_keeps_the_script_and_world_running() {
        let mut p = recorder();
        let mut held = Vec::new();
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true), Some(true));
        assert_eq!(p.calls, vec![("script", false), ("game", false)], "both natives must unpause, never pause");
        assert_eq!(held, vec![7]);
        // the script thread is made unpausable once; the game is unpaused every frame
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true), Some(true));
        assert_eq!(p.calls[2..], [("game", false)]);
        assert_eq!(held, vec![7]);
    }

    #[test]
    fn the_script_thread_gets_its_pause_back_when_the_gate_closes() {
        let mut p = recorder();
        let mut held = Vec::new();
        enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true);
        p.calls.clear();
        // the last friend left (or we left the world, or the plugin unloads): pausable again
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 0, true), None);
        assert_eq!(p.calls, vec![("script", true)], "never SET_GAME_PAUSED when giving the pause back");
        assert!(held.is_empty());
        assert_eq!(enforce_host_pause(&mut p, &mut held, None, 0, true), None);
        assert_eq!(p.calls.len(), 1, "nothing more to give back");
    }

    #[test]
    fn a_held_thread_gets_its_pause_back_only_on_itself() {
        let mut p = recorder();
        let mut held = Vec::new();
        enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true);
        // the host moved our tick to another script thread: that one is made unpausable too
        p.thread = Some(9);
        enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true);
        assert_eq!(held, vec![7, 9]);
        p.calls.clear();
        assert_eq!(enforce_host_pause(&mut p, &mut held, None, 0, true), None);
        assert_eq!(p.calls, vec![("script", true)]);
        assert_eq!(held, vec![7], "SET_THIS_SCRIPT_CAN_BE_PAUSED only reaches the running thread");
        p.thread = Some(7);
        enforce_host_pause(&mut p, &mut held, None, 0, true);
        assert!(held.is_empty());
        // a failed call keeps it held, to try again next frame
        let mut failing = PauseRecorder { script: false, game: true, thread: Some(3), ..PauseRecorder::default() };
        let mut held = vec![3];
        enforce_host_pause(&mut failing, &mut held, None, 0, true);
        assert_eq!(held, vec![3]);
    }

    #[test]
    fn a_failed_pause_native_is_reported_and_not_held() {
        let mut p = PauseRecorder { script: false, game: true, thread: Some(7), ..PauseRecorder::default() };
        let mut held = Vec::new();
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true), Some(false));
        assert!(held.is_empty());
        let mut p = PauseRecorder { script: true, game: true, thread: None, ..PauseRecorder::default() };
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 1, true), Some(false), "no thread id, no hold");
        assert!(held.is_empty());
    }

    #[test]
    fn the_worker_knows_when_the_game_runs_no_scripts() {
        let now = Instant::now();
        assert!(!scripts_stopped(None, now), "before the first tick the worker works as before");
        assert!(!scripts_stopped(Some(now), now));
        assert!(!scripts_stopped(Some(now), now + Duration::from_millis(100)));
        assert!(scripts_stopped(Some(now), now + PAUSE_GAP));
        assert!(!scripts_stopped(Some(now + PAUSE_GAP), now), "a tick newer than now is not a pause");
    }

    #[test]
    fn a_parked_mirrored_car_is_put_on_our_ground_and_a_moving_one_follows_the_host() {
        let t = Instant::now();
        let mut g = GroundFix::default();
        // moving: the host's height, nothing to settle
        assert_eq!(g.plan(false, 30.0, t), (false, 30.0));
        // parked: settle now, then keep our ground's offset (the host had it 1.5 m up)
        assert_eq!(g.plan(true, 30.0, t), (true, 30.0));
        g.settled(30.0, Some(28.5), t);
        assert_eq!(g.plan(true, 30.0, t + Duration::from_millis(16)), (false, 28.5));
        // settled again a while later (the ground may have streamed in), not every frame
        assert!(g.plan(true, 30.0, t + GROUND_FIX_RETRY).0);
        // a probe that went far (a bridge, nothing under it) is not trusted
        g.settled(30.0, Some(30.0 - GROUND_FIX_MAX - 1.0), t + GROUND_FIX_RETRY);
        assert_eq!(g.plan(true, 30.0, t + GROUND_FIX_RETRY).1, 28.5, "the last good offset stays");
        g.settled(30.0, None, t);
        g.settled(30.0, Some(f32::NAN), t);
        assert_eq!(g.plan(true, 30.0, t).1, 28.5);
        // moving again: the fix is dropped
        assert_eq!(g.plan(false, 31.0, t), (false, 31.0));
        assert_eq!(g, GroundFix::default());
    }

    #[test]
    fn a_moving_mirrored_car_rides_on_our_ground() {
        // the host's far traffic 2 m up: our ground at 10, its model rides 0.6 over the ground
        assert_eq!(moving_car_z(12.6, Some(10.0), 0.6), 10.6);
        // the host's height when ours is far off (a jump, a bridge over the probe) or not known
        assert_eq!(moving_car_z(20.0, Some(10.0), 0.6), 20.0);
        assert_eq!(moving_car_z(12.6, None, 0.6), 12.6);
        assert_eq!(moving_car_z(12.6, Some(f32::NAN), 0.6), 12.6);
    }

    #[test]
    fn the_build_line_hashes_the_running_module_file() {
        // in a test the module is the test executable: the path is the file itself, not a guess
        // of "altify_mp.dll" in its folder
        let p = crate::workshop::module_path().expect("module path");
        assert!(p.is_file(), "{p:?}");
        assert_eq!(crate::workshop::plugins_dir(), p.parent().map(std::path::Path::to_path_buf));
        assert!(own_build().contains(&crate::workshop::sha256_file(&p).unwrap()[..12]));
    }

    #[test]
    fn an_empty_kit_list_does_not_undress_a_puppet() {
        assert_eq!(puppet_look("S=d0f4444;K=", true), "S=d0f4444", "no kits read: clothes kept");
        assert_eq!(puppet_look("K=", true), "");
        assert_eq!(puppet_look("S=d0f4444;K=49400ca6:44e21c90,5d8591e", true), "S=d0f4444;K=49400ca6:44e21c90,5d8591e", "a story lead wears the kits as they came");
        assert_eq!(puppet_look("S=;K=1:2", true), "S=;K=1:2");
        // any other body (a Play-as model such as cs_mandy): the trainer undressed it and the kits
        // did not go on (seen live): it keeps the clothes its model spawned with
        assert_eq!(puppet_look("S=444;K=49400ca6:44e21c90,6539db49:44e21c90", false), "S=444");
    }

    #[test]
    fn the_host_holds_at_most_max_local_copies_per_player() {
        let mut s = host_with_peers(2);
        for id in 1..=crate::carpool::MAX_LOCAL as u16 {
            assert!(host_take_share(&mut s, 1, id, 0xabc, [0.0; 3], 0.0));
        }
        assert!(!host_take_share(&mut s, 1, 99, 0xabc, [0.0; 3], 0.0), "the seventh car of one player");
        assert!(host_take_share(&mut s, 2, 1, 0xabc, [0.0; 3], 0.0), "another player still can");
        assert!(!host_take_share(&mut s, 2, 1, 0xabc, [0.0; 3], 0.0), "the same id is one car");
        // made copies count too
        let mut s = host_with_peers(1);
        s.carpool.peers.insert((1, 5), [50, 1]);
        assert!(!host_take_share(&mut s, 1, 5, 0xabc, [0.0; 3], 0.0), "already made");
        s.role = Some(Role::Joiner);
        assert!(!host_take_share(&mut s, 1, 6, 0xabc, [0.0; 3], 0.0), "only a host makes copies");
    }

    #[test]
    fn the_players_own_car_stays_when_the_hosts_copy_goes() {
        let mut s = host_with_peers(1);
        s.role = Some(Role::Joiner);
        s.carpool.local.insert(3, [70, 1]);
        s.carpool.own_cars.insert([70, 1], 0xabc);
        joiner_share_gone(&mut s, 3);
        assert!(s.carpool.local.is_empty());
        assert!(s.to_delete.is_empty(), "never deleted from the player's world");
        assert!(s.carpool.unshared.contains(&[70, 1]) && !s.carpool.own_cars.contains_key(&[70, 1]), "and not shared again");
        joiner_share_gone(&mut s, 9);
        assert!(s.to_delete.is_empty());
    }

    #[test]
    fn a_long_gap_in_the_tick_snaps_the_remotes_once() {
        let mut s = host_with_peers(2);
        note_tick_gap(&mut s, Some(Duration::from_millis(16)));
        assert!(!s.snap_remotes, "an ordinary frame does not snap");
        note_tick_gap(&mut s, None);
        assert!(!s.snap_remotes, "the first frame does not snap");
        s.host_pause_open = true;
        note_tick_gap(&mut s, Some(PAUSE_GAP * 4));
        assert!(s.snap_remotes);
        assert!(!s.host_pause_open, "after a real pause the pause key starts over");
        assert_eq!(s.pause_gaps, 1);
        assert_eq!(apply_snap_requests(&mut s), 2);
        // a joiner snaps its puppets after its own pause too
        s.role = Some(Role::Joiner);
        note_tick_gap(&mut s, Some(PAUSE_GAP));
        assert!(s.snap_remotes);
        // nobody to snap: nothing asked, and the pause key state is dropped
        let mut alone = host_with_peers(0);
        alone.host_pause_open = true;
        note_tick_gap(&mut alone, Some(PAUSE_GAP * 4));
        assert!(!alone.snap_remotes && !alone.host_pause_open);
        let mut out = host_with_peers(1);
        out.role = None;
        note_tick_gap(&mut out, Some(PAUSE_GAP * 4));
        assert!(!out.snap_remotes, "not in a world");
    }

    #[test]
    fn host_pause_opt_out_restores_normal_pause() {
        let mut p = recorder();
        assert_eq!(enforce_host_pause(&mut p, &mut Vec::new(), Some(Role::Host), 1, false), None);
        assert!(p.calls.is_empty(), "host_pause=0 makes no native pause calls: {:?}", p.calls);
        assert!(!host_pause_setting(Some("0")));
        assert!(!host_pause_setting(Some("off")));
        assert!(host_pause_setting(None));
        assert!(host_pause_setting(Some("1")));
    }

    #[test]
    fn host_pause_gate_needs_a_host_and_a_remote_player() {
        let mut p = recorder();
        let mut held = Vec::new();
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Host), 0, true), None);
        assert_eq!(enforce_host_pause(&mut p, &mut held, Some(Role::Joiner), 1, true), None);
        assert_eq!(enforce_host_pause(&mut p, &mut held, None, 1, true), None);
        assert!(p.calls.is_empty());
    }

    #[test]
    fn pause_key_mounts_and_unmounts_with_one_snap_request() {
        let mut s = host_with_peers(2);
        assert!(!host_pause_key(&mut s, true), "first press opens the screen");
        assert!(s.host_pause_open);
        assert!(!s.snap_remotes);
        assert!(!host_pause_key(&mut s, true), "auto-repeat must not close it");
        assert!(s.host_pause_open);
        assert!(!host_pause_key(&mut s, false));
        assert!(s.host_pause_open);
        assert!(host_pause_key(&mut s, true), "the next press closes it and asks for a snap");
        assert!(!s.host_pause_open);
        assert!(s.snap_remotes);
        assert!(!host_pause_key(&mut s, true), "holding the key does not ask twice");
        assert!(s.snap_remotes);
        assert_eq!(apply_snap_requests(&mut s), 2);
        assert!(!s.snap_remotes);
        assert!(s.players.values().all(|r| r.snap));
        assert_eq!(apply_snap_requests(&mut s), 0, "the request is consumed exactly once");
        for r in s.players.values_mut() {
            assert!(begin_snap(r));
            assert!(!begin_snap(r));
        }
    }

    #[test]
    fn pause_key_has_no_effect_without_a_host_peer() {
        let mut alone = Shared::default();
        alone.role = Some(Role::Host);
        assert!(!host_pause_key(&mut alone, true));
        assert!(!alone.host_pause_open);
        assert!(!alone.snap_remotes);

        let mut joiner = host_with_peers(1);
        joiner.role = Some(Role::Joiner);
        assert!(!host_pause_key(&mut joiner, true));
        assert!(!joiner.host_pause_open);
        assert!(!joiner.snap_remotes);
    }

    #[test]
    fn unpause_snap_resets_each_vehicle_interpolation() {
        let mut s = host_with_peers(2);
        let start = Pose { pos: [0.0; 3], heading: 0.0, vel: [0.0; 3] };
        let target = Pose { pos: [2.0, 0.0, 0.0], heading: 0.0, vel: [0.0; 3] };
        for r in s.players.values_mut() {
            r.car_smooth.step(0.0, start, 100.0);
            let before = r.car_smooth.step(0.1, target, 100.0);
            assert!(before.pos[0] < target.pos[0], "normal smoothing must not be at the target");
            r.snap = true;
        }
        s.snap_remotes = true;
        assert_eq!(apply_snap_requests(&mut s), 2);
        for r in s.players.values_mut() {
            assert!(begin_snap(r));
            let after = r.car_smooth.step(0.2, target, 100.0);
            assert_eq!(after.pos, target.pos, "the vehicle interpolation must be reset before the first snap step");
            assert!(!begin_snap(r));
        }
    }

    #[test]
    fn ending_a_session_clears_a_pending_respawn() {
        let mut shared = Shared::default();
        shared.local_respawn = Some(LocalRespawn::new(Instant::now()));
        clear_local_respawn(&mut shared);
        assert!(shared.local_respawn.is_none());
    }

    #[test]
    fn respawn_clears_when_the_game_has_already_restored_health() {
        let now = Instant::now();
        assert_eq!(
            local_respawn_step(Some(LocalRespawn::new(now)), now, Some(1)),
            (None, LocalRespawnStep::Clear)
        );
    }

    #[test]
    fn an_unread_health_is_not_a_death() {
        let now = Instant::now();
        let pending = LocalRespawn::new(now);
        // the health native failing at the due time: nothing is revived and nothing is used up
        assert_eq!(local_respawn_step(Some(pending), pending.due, None), (Some(pending), LocalRespawnStep::Wait));
        assert_eq!(local_respawn_step(None, pending.due, None), (None, LocalRespawnStep::Wait));
        // read again and still dead: the first attempt
        assert_eq!(local_respawn_step(Some(pending), pending.due, Some(0)).1, LocalRespawnStep::Revive(1));
    }

    #[test]
    fn max_health_is_read_as_a_positive_int() {
        assert_eq!(ped_max_health(200), Some(200));
        assert_eq!(ped_max_health(0x1234_5678_0000_00c8), Some(200), "only the low half counts");
        assert_eq!(ped_max_health(0), None);
        assert_eq!(ped_max_health(u64::from((-5i32) as u32)), None);
        assert_eq!(ped_max_health(u64::MAX), None, "-1 sign extended");
    }

    /// A small deterministic generator.
    struct Rng(u64);
    impl Rng {
        fn f(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % 1_000_000) as f64 / 1_000_000.0
        }
    }

    /// The game's part of a puppet on foot, simulated: it walks toward where it was sent at its
    /// pace's speed (getting up to speed takes a moment), stands on the ground under it, and
    /// falls when it is put in the air.
    struct Body {
        pos: [f32; 3],
        vz: f32,
        speed: f32,
        goal: Option<([f32; 3], f32)>,
    }

    impl Body {
        fn step(&mut self, dt: f32, ground: Ground) {
            let want = match self.goal {
                Some((to, blend)) if blend > 0.0 && (to[0] - self.pos[0]).hypot(to[1] - self.pos[1]) > 0.3 => body_speed(blend),
                _ => 0.0,
            };
            // a body slower than its pace says (a slope, a kerb, another ped), and one that stands
            // stuck now and then: BODY = (speed factor, stuck for s, every s)
            let (slow, stuck, every) = BODY.with(|b| b.get());
            let clock = CLOCK.with(|c| {
                c.set(c.get() + dt);
                c.get()
            });
            let want = if every > 0.0 && clock % every < stuck { 0.0 } else { want * slow };
            self.speed += (want - self.speed) * (1.0 - (-dt / 0.25).exp());
            if let Some((to, _)) = self.goal {
                let (dx, dy) = (to[0] - self.pos[0], to[1] - self.pos[1]);
                let l = dx.hypot(dy);
                if l > 0.01 {
                    let d = (self.speed * dt).min(l);
                    self.pos[0] += dx / l * d;
                    self.pos[1] += dy / l * d;
                }
            }
            // the ground under its feet (looked for from its own height: the floor it is on)
            let floor = ground(self.pos[0], self.pos[1], self.pos[2] + 0.3).map_or(f32::MIN, |g| g + PED_ORIGIN);
            if self.pos[2] > floor + 0.35 {
                self.vz -= 9.8 * dt;
                self.pos[2] = (self.pos[2] + self.vz * dt).max(floor);
            } else {
                // on it: up and down the slope with the ground
                self.pos[2] = floor;
                self.vz = 0.0;
            }
        }
    }

    /// A pose as a protocol 6 state carries it (quantised), its move state from its speed as the
    /// plugin and the bot set it.
    fn on_wire(p: Pose, air: bool) -> Pose {
        let mv = Move::from_speed(p.vel[0].hypot(p.vel[1]));
        let w = crate::proto::wire_state(crate::proto::PlayerState { pos: p.pos, heading: p.heading, vel: p.vel, mv, air, health: 200, ..Default::default() });
        Pose { pos: w.pos, heading: w.heading, vel: w.vel }
    }

    /// The speed (m/s) the simulated body goes at for a blend (what `Body` does).
    fn body_speed(blend: f32) -> f32 {
        match blend {
            b if b <= 1.0 => 1.4 * b,
            b if b <= 2.0 => 1.4 + (b - 1.0) * 2.6,
            b => 4.0 + (b - 2.0) * 2.5,
        }
    }

    thread_local! {
        /// The walk simulations feed states as protocol 5 sent them (unquantised).
        static V5: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static BODY: std::cell::Cell<(f32, f32, f32)> = const { std::cell::Cell::new((1.0, 0.0, 0.0)) };
        static CLOCK: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    }

    /// What a walk came to.
    #[derive(Debug, Default)]
    struct Seen {
        snaps: u32,
        lifts: u32,
        /// Ticks the puppet was put somewhere, and the largest change of height a blend made in one tick (m).
        placed: u32,
        z_step: f32,
        /// The farthest behind (m), and the largest height difference to its player (m).
        behind: f32,
        dz: f32,
        /// Ticks the rule before this one (a height difference over 4 m is a snap) would have fired.
        old_rule: u32,
        /// Where the puppet ended, and the last pose shown for its player.
        end: [f32; 3],
        target: [f32; 3],
        /// Pace kept (its own distance over its player's) while the player walks and runs, as
        /// `/players` shows it.
        kept: [f32; 2],
    }

    /// A player walking for `secs`: `player(t)` is where it is, how it moves and whether it is in
    /// the air; states go out 20 times a second over a link with `lag` (s, one way), `jitter` and
    /// `loss`; a watcher 100 times a second steers a simulated puppet over its own `ground`.
    fn walk(secs: f64, player: &dyn Fn(f64) -> (Pose, bool), ground: Ground, start: [f32; 3], lag: f64, jitter: f64, loss: f64, seed: u64) -> Seen {
        let mut rng = Rng(seed);
        let mut arrivals: Vec<(f64, u32, Pose, bool)> = Vec::new();
        let mut t = 0.0;
        while t < secs {
            if rng.f() >= loss {
                let (p, air) = player(t);
                // as the state reaches the other side: quantised (protocol 6), or as it was (5)
                let p = if V5.with(|v| v.get()) { p } else { on_wire(p, air) };
                arrivals.push((t + lag + rng.f() * jitter, (t * 1000.0) as u32 + 9_000_000, p, air));
            }
            t += 0.05;
        }
        arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let t0 = Instant::now();
        let (mut track, mut w) = (Track::default(), Walk::default());
        let mut body = Body { pos: start, vz: 0.0, speed: 0.0, goal: None };
        let (mut next, mut air, mut seen) = (0, false, Seen::default());
        let mut last_put: Option<f32> = None;
        let mut now = 0.0;
        while now < secs {
            while next < arrivals.len() && arrivals[next].0 <= now {
                track.push(arrivals[next].0, arrivals[next].1, arrivals[next].2);
                air = arrivals[next].3;
                next += 1;
            }
            if let Some(p) = track.at(now) {
                let out = plan(&mut w, t0 + Duration::from_secs_f64(now), body.pos, p, air, false, 0, ground);
                if !out.snapped && (body.pos[2] - p.pos[2]).abs() > 4.0 {
                    seen.old_rule += 1;
                }
                if let Some((pos, _, vel)) = out.place {
                    seen.placed += 1;
                    if !out.snapped {
                        // a blend: how far from where it was put the tick before (or from where it stood)
                        seen.z_step = seen.z_step.max((pos[2] - last_put.unwrap_or(body.pos[2])).abs());
                    }
                    last_put = Some(pos[2]);
                    body.pos = pos;
                    body.vz = vel[2];
                    if out.snapped {
                        body.goal = None;
                    }
                }
                if out.place.is_none() {
                    last_put = None;
                }
                if let Some((to, blend, _)) = out.go {
                    body.goal = Some((to, blend));
                }
                body.step(0.01, ground);
                if !out.snapped && now > 3.0 {
                    seen.behind = seen.behind.max(out.err);
                    seen.dz = seen.dz.max((body.pos[2] - p.pos[2]).abs());
                }
                seen.target = p.pos;
            }
            now += 0.01;
        }
        seen.snaps = w.snaps;
        seen.lifts = w.lifts;
        seen.end = body.pos;
        seen.kept = w.paced_by.map(ratio);
        seen
    }

    /// A walker on a winding way: it strolls, runs and stands in turn (0 to 4.5 m/s). (x, y),
    /// the velocity and the heading at `t`.
    fn stroll(t: f64) -> ([f32; 2], [f32; 2], f32) {
        // the way is integrated in 5 ms steps from the start
        let (mut x, mut y, mut v, mut th) = (0.0f64, 0.0f64, 0.0, 0.0);
        let mut u = 0.0;
        while u <= t {
            v = (2.0 + 2.5 * (0.31 * u).sin()).max(0.0);
            th = 0.9 * (0.17 * u).sin();
            x += v * th.cos() * 0.005;
            y += v * th.sin() * 0.005;
            u += 0.005;
        }
        ([x as f32, y as f32], [(v * th.cos()) as f32, (v * th.sin()) as f32], ((-th.cos()).atan2(th.sin()).to_degrees() as f32).rem_euclid(360.0))
    }

    /// `stroll`, read once for every 5 ms of `secs` (the integration is not done again per state).
    fn strolled(secs: f64) -> Vec<([f32; 2], [f32; 2], f32)> {
        let (mut x, mut y) = (0.0f64, 0.0f64);
        (0..=(secs / 0.005) as usize + 1)
            .map(|i| {
                let u = i as f64 * 0.005;
                let v = (2.0 + 2.5 * (0.31 * u).sin()).max(0.0);
                let th = 0.9 * (0.17 * u).sin();
                let out = ([x as f32, y as f32], [(v * th.cos()) as f32, (v * th.sin()) as f32], ((-th.cos()).atan2(th.sin()).to_degrees() as f32).rem_euclid(360.0));
                x += v * th.cos() * 0.005;
                y += v * th.sin() * 0.005;
                out
            })
            .collect()
    }

    /// A hillside: 35 % up along x, 20 % along y, with humps (slopes up to about 70 %).
    fn hill(x: f32, y: f32) -> f32 {
        0.35 * x + 0.2 * y + 2.0 * (x / 6.0).sin() + 1.0 * (y / 4.0).sin()
    }

    const SECS: f64 = 120.0;
    // the link of the task: 100 ms one way, 40 ms of jitter, 4 % lost
    const LINK: (f64, f64, f64) = (0.100, 0.040, 0.04);

    /// Player states as round 19 (protocol 5) and round 24 (protocol 6) carried them: places from
    /// the logs, the bot's walk (1.5 m/s) and run (4.5), and a 3 m/s jog and a 5.7 sprint (the
    /// fastest a puppet was seen going in round 24), in the directions the bots went.
    fn logged_states() -> Vec<Pose> {
        let at = [[-568.4644, 1480.9609, 3.0480578], [-603.33203, 1476.8341, 3.0422683], [-576.1328, 1449.9219, 2.9921875], [-7333.21, 1791.48, 61.37], [-582.44, 1471.0724, 2.99]];
        let mut out = Vec::new();
        for (i, pos) in at.into_iter().enumerate() {
            for (j, speed) in [0.0f32, 0.5, 1.2, 1.5, 2.0, 3.0, 4.5, 5.2, 5.7, 7.0].into_iter().enumerate() {
                let a = (i * 10 + j) as f32 * 0.7339;
                let vel = [speed * a.cos(), speed * a.sin(), 0.0];
                out.push(Pose { pos, heading: (-vel[0]).atan2(vel[1]).to_degrees().rem_euclid(360.0), vel });
            }
        }
        out
    }

    #[test]
    fn protocol_6_states_steer_a_puppet_as_protocol_5_did() {
        // round 24 (protocol 6) snapped 3.67 times per puppet a minute against 0.76 in round 19;
        // a state's speed, move state and heading come through as before, and a puppet given the
        // same state is given the same task, puppet 0.5, 3 and 6 m behind its player
        let t0 = Instant::now();
        let flat = |_x: f32, _y: f32, _from: f32| Some(0.0);
        for p5 in logged_states() {
            let speed = p5.vel[0].hypot(p5.vel[1]);
            let st = crate::proto::PlayerState { pos: p5.pos, heading: p5.heading, vel: p5.vel, mv: Move::from_speed(speed), health: 200, ..Default::default() };
            let w = crate::proto::wire_state(st);
            assert_eq!(w.mv, st.mv, "{p5:?}");
            let p6 = Pose { pos: w.pos, heading: w.heading, vel: w.vel };
            assert!((p6.vel[0].hypot(p6.vel[1]) - speed).abs() < 0.02, "{p5:?} {p6:?}");
            assert_eq!(pace_of(p6.vel[0].hypot(p6.vel[1])).0, pace_of(speed).0, "{p5:?}");
            for back in [0.5f32, 3.0, 6.0] {
                let dir = if speed > 0.0 { [p5.vel[0] / speed, p5.vel[1] / speed] } else { [1.0, 0.0] };
                let cur = [p5.pos[0] - dir[0] * back, p5.pos[1] - dir[1] * back, p5.pos[2]];
                let (a, b) = (plan(&mut Walk::default(), t0, cur, p5, false, false, 1, &flat), plan(&mut Walk::default(), t0, cur, p6, false, false, 1, &flat));
                let (Some(ga), Some(gb)) = (a.go, b.go) else { panic!("{p5:?} {a:?} {b:?}") };
                assert!((ga.1 - gb.1).abs() < 0.01, "same pace: {p5:?} {ga:?} {gb:?}");
                assert!((0..3).all(|i| (ga.0[i] - gb.0[i]).abs() < 0.05), "same spot: {ga:?} {gb:?}");
                assert_eq!((a.snapped, b.snapped), (false, false));
            }
        }
    }

    #[test]
    fn a_runner_gets_a_run_or_sprint_at_its_speed() {
        // the bot's runner at 3, 4.5 and 5.7 m/s, as protocol 6 carries it: a run (pace 2) or a
        // sprint (3), at a blend the game walks at the runner's speed
        let t0 = Instant::now();
        let flat = |_x: f32, _y: f32, _from: f32| Some(0.0);
        for (speed, pace) in [(3.0f32, 2u8), (4.5, 2), (5.7, 3)] {
            for p in logged_states().into_iter().step_by(10) {
                let a = p.heading.to_radians();
                let vel = [-a.sin() * speed, a.cos() * speed, 0.0];
                let p = on_wire(Pose { vel, ..p }, false);
                let mut w = Walk::default();
                let out = plan(&mut w, t0, p.pos, p, false, false, 1, &flat);
                let (_, blend, _) = out.go.expect("a task");
                assert_eq!(w.pace, pace, "{speed} m/s");
                assert!((body_speed(blend) - speed).abs() < 0.1, "{speed} m/s: blend {blend} walks {}", body_speed(blend));
            }
            // and over the bad link a straight run keeps its pace and never snaps
            let player = move |t: f64| (Pose { pos: [speed * t as f32, 0.0, PED_ORIGIN], heading: 270.0, vel: [speed, 0.0, 0.0] }, false);
            for seed in 1..=4u64 {
                let s = walk(60.0, &player, &flat, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 7919);
                assert_eq!(s.snaps, 0, "{speed} m/s seed {seed}: {s:?}");
                assert!(s.behind < 4.0, "{speed} m/s seed {seed}: {s:?}");
                if (3.5..5.5).contains(&speed) {
                    assert!((0.95..=1.25).contains(&s.kept[1]), "{speed} m/s seed {seed}: pace kept {:?}", s.kept);
                }
            }
        }
    }

    #[test]
    fn walkers_keep_pace_over_protocol_6_as_over_protocol_5() {
        // round 24 read pace kept walk 0.36 to 1.14 (round 19: 1.03 to 1.20); simulated, both
        // protocols keep it between 0.95 and 1.25 on flat ground and on the slope
        let way = strolled(SECS);
        let flat_player = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            (Pose { pos: [xy[0], xy[1], PED_ORIGIN], heading: h, vel: [v[0], v[1], 0.0] }, false)
        };
        let slope_player = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            let ahead = hill(xy[0] + v[0] * 0.01, xy[1] + v[1] * 0.01);
            let z = hill(xy[0], xy[1]);
            (Pose { pos: [xy[0], xy[1], z + PED_ORIGIN], heading: h, vel: [v[0], v[1], (ahead - z) / 0.01] }, false)
        };
        let flat = |_x: f32, _y: f32, _from: f32| Some(0.0);
        let slope = |x: f32, y: f32, _from: f32| Some(hill(x, y));
        for v5 in [false, true] {
            V5.with(|v| v.set(v5));
            for seed in 1..=4u64 {
                let a = walk(SECS, &flat_player, &flat, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 7919);
                let b = walk(SECS, &slope_player, &slope, [0.0, 0.0, hill(0.0, 0.0) + PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 7919);
                for s in [a, b] {
                    assert_eq!(s.snaps, 0, "protocol {} seed {seed}: {s:?}", if v5 { 5 } else { 6 });
                    assert!((0.95..=1.25).contains(&s.kept[0]), "protocol {} seed {seed}: pace kept {:?}", if v5 { 5 } else { 6 }, s.kept);
                }
            }
        }
        V5.with(|v| v.set(false));
    }

    #[test]
    fn players_shows_the_measured_loss_and_the_world_rate() {
        use crate::mirror::LinkInfo;
        let m = LinkInfo { relay: false, rtt_ms: 3, loss: 0.0 };
        // a perfect link says so: 0 % lost is a figure too (round 24 showed nothing)
        assert_eq!(link_text("direct", m, Some(m), Some(10.0)), "direct 3 ms, 0.0 % lost, world 10/s");
        assert_eq!(link_text("relay", LinkInfo { relay: true, rtt_ms: 120, loss: 2.4 }, None, None), "relay 120 ms, 2.4 % lost");
        assert_eq!(link_text("direct", m, Some(LinkInfo { rtt_ms: 300, loss: 4.0, ..m }), Some(5.0)), "direct 3 ms, 0.0 % lost (simulated 300 ms, 4.0 % lost), world 5/s");
        assert_eq!(link_text("connecting", m, None, Some(10.0)), "connecting");
    }

    #[test]
    fn the_stroll_table_is_the_stroll() {
        let way = strolled(20.0);
        let (a, b) = (way[(17.3 / 0.005) as usize], stroll(17.3));
        assert!((a.0[0] - b.0[0]).abs() < 0.05 && (a.0[1] - b.0[1]).abs() < 0.05, "{a:?} {b:?}");
    }

    #[test]
    fn a_walk_on_a_slope_over_a_bad_link_never_snaps() {
        let way = strolled(SECS);
        // both worlds have the same hillside; the player stands on it
        let player = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            // its height changes as it walks the slope: the velocity says so too
            let ahead = hill(xy[0] + v[0] * 0.01, xy[1] + v[1] * 0.01);
            let z = hill(xy[0], xy[1]);
            (Pose { pos: [xy[0], xy[1], z + PED_ORIGIN], heading: h, vel: [v[0], v[1], (ahead - z) / 0.01] }, false)
        };
        let ground = |x: f32, y: f32, _from: f32| Some(hill(x, y));
        for seed in 1..=8u64 {
            let s = walk(SECS, &player, &ground, [0.0, 0.0, hill(0.0, 0.0) + PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 7919);
            assert_eq!(s.snaps, 0, "seed {seed}: {s:?}");
            assert_eq!((s.placed, s.lifts), (0, 0), "seed {seed}: never put anywhere, the game walks it: {s:?}");
            assert!(s.behind < 4.0, "seed {seed}: {s:?}");
        }
    }

    /// The stroll on flat ground over the bad link, with a body `slow` times as fast as its pace
    /// says and stuck for `stuck` s of every `every` s.
    fn flat_stroll(slow: f32, stuck: f32, every: f32, seed: u64) -> Seen {
        let way = strolled(SECS);
        let player = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            (Pose { pos: [xy[0], xy[1], PED_ORIGIN], heading: h, vel: [v[0], v[1], 0.0] }, false)
        };
        let ground = |_x: f32, _y: f32, _from: f32| Some(0.0);
        BODY.with(|b| b.set((slow, stuck, every)));
        CLOCK.with(|c| c.set(0.0));
        let s = walk(SECS, &player, &ground, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed);
        BODY.with(|b| b.set((1.0, 0.0, 0.0)));
        s
    }

    #[test]
    fn a_slow_or_briefly_stuck_puppet_catches_up_without_a_snap() {
        for seed in 1..=6u64 {
            // the game walks it 20 % slower than asked: the chase makes up for it
            let s = flat_stroll(0.8, 0.0, 0.0, seed * 7919);
            assert_eq!(s.snaps, 0, "seed {seed}: {s:?}");
            assert!(s.behind < 4.0, "seed {seed}: {s:?}");
            // stuck 1.5 s of every 20 (a kerb, another ped): it falls up to some metres behind
            // and runs to catch up; at most one snap in two minutes
            let s = flat_stroll(0.9, 1.5, 20.0, seed * 7919);
            assert!(s.snaps <= 1, "seed {seed}: {s:?}");
        }
        // stuck for good: put on the spot again and again, as before
        assert!(flat_stroll(1.0, 9.0, 10.0, 7).snaps >= 5);
    }

    #[test]
    fn follow_never_sprints_away_from_a_player_it_is_ahead_of() {
        // ahead by 3 m of a walker: slower than the walker, not the sprint of the old band
        let (pace, blend) = follow(1.5, 3.0, 3.0);
        assert!(pace == 1 && blend < blend_for(1.5), "{pace} {blend}");
        // never below half its player's speed
        assert!(follow(4.5, 9.0, 9.0).1 >= blend_for(2.25) - 1e-4);
        // behind or beside: the chase
        assert_eq!(follow(1.5, 3.0, -3.0), chase(1.5, 3.0));
        assert_eq!(follow(1.5, 3.0, 0.2), chase(1.5, 3.0));
        // the room: a closing puppet is left alone up to the hard limit
        assert_eq!(hard_room(4.0), HARD_MIN);
        assert!(hard_room(6.75) > 11.0 && hard_room(12.0) == 14.0);
    }

    #[test]
    fn a_player_on_another_ground_than_ours_never_snaps_its_puppet() {
        // round 14: the bots walk a flat plane at the host's height, the host's ground there is
        // a slope up to 4.5 m above and below it. The puppets stand on the ground.
        let way = strolled(SECS);
        let player = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            (Pose { pos: [xy[0], xy[1], PED_ORIGIN], heading: h, vel: [v[0], v[1], 0.0] }, false)
        };
        let slope = |x: f32, _y: f32| 4.5 * (x / 12.0).sin();
        // looking down from under the ground finds nothing
        let ground = |x: f32, y: f32, from: f32| (from >= slope(x, y)).then(|| slope(x, y));
        let mut old = 0;
        for seed in 1..=8u64 {
            let s = walk(SECS, &player, &ground, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 104_729);
            assert_eq!(s.snaps, 0, "seed {seed}: {s:?}");
            assert_eq!((s.placed, s.lifts), (0, 0), "seed {seed}: it stays on our ground: {s:?}");
            assert!(s.dz > 4.0, "seed {seed}: the heights do differ: {s:?}");
            old += s.old_rule;
        }
        assert!(old > 1000, "the rule before this one fired here: {old} ticks");
    }

    #[test]
    fn a_jump_is_left_to_the_puppet_and_a_flight_is_carried() {
        let way = strolled(SECS);
        let flat = |_x: f32, _y: f32, _from: f32| Some(0.0);
        // a hop of 1.2 m every 3 s
        let hops = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            let u = (t % 3.0) as f32;
            let up = if u < 1.0 { 4.8 * u * (1.0 - u) } else { 0.0 };
            (Pose { pos: [xy[0], xy[1], PED_ORIGIN + up], heading: h, vel: [v[0], v[1], if u < 1.0 { 4.8 * (1.0 - 2.0 * u) } else { 0.0 }] }, u < 1.0)
        };
        let s = walk(SECS, &hops, &flat, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, 5);
        assert_eq!((s.snaps, s.placed, s.lifts), (0, 0, 0), "{s:?}");
        // off the ground for 10 s of every 20: up to 8 m and down again, moving on meanwhile
        let flight = |t: f64| {
            let (xy, v, h) = way[(t / 0.005) as usize];
            let u = (t % 20.0) as f32;
            let a = (u - 10.0) / 10.0 * std::f32::consts::PI;
            let (up, vz) = if u >= 10.0 { (8.0 * a.sin(), 8.0 * a.cos() * std::f32::consts::PI / 10.0) } else { (0.0, 0.0) };
            (Pose { pos: [xy[0], xy[1], PED_ORIGIN + up], heading: h, vel: [v[0], v[1], vz] }, u >= 10.0 && up > 0.05)
        };
        for seed in 1..=4u64 {
            let s = walk(SECS, &flight, &flat, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, seed * 31);
            assert_eq!(s.snaps, 0, "seed {seed}: {s:?}");
            assert!((5..=7).contains(&s.lifts), "seed {seed}: carried once per flight: {s:?}");
            assert!(s.z_step < 0.15, "seed {seed}: no jump in height, a blend: {s:?}");
            assert!(s.dz < 2.2 && s.behind < 4.0, "seed {seed}: it stays with its player: {s:?}");
        }
    }

    #[test]
    fn a_puppet_on_the_wrong_floor_is_brought_to_its_players_floor() {
        // a deck 3.5 m over the ground; the player stands on it, the puppet under it
        let deck = |_x: f32, _y: f32, from: f32| Some(if from >= 3.5 { 3.5 } else { 0.0 });
        let player = |_t: f64| (Pose { pos: [1.0, 0.0, 3.5 + PED_ORIGIN], heading: 0.0, vel: [0.0; 3] }, false);
        let s = walk(6.0, &player, &deck, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, 3);
        assert_eq!((s.snaps, s.lifts), (0, 1), "{s:?}");
        assert!((s.end[2] - 4.5).abs() < 0.01, "on the deck: {s:?}");
        assert!(s.z_step < 0.13, "brought up over some ticks: {s:?}");
        // our world has no deck there: the puppet stays on our ground and is never touched
        let bare = |_x: f32, _y: f32, _from: f32| Some(0.0);
        let s = walk(6.0, &player, &bare, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, 3);
        assert_eq!((s.snaps, s.lifts, s.placed), (0, 0, 0), "{s:?}");
        assert!((s.end[2] - 1.0).abs() < 0.01);
    }

    #[test]
    fn a_teleport_is_one_snap_onto_our_ground() {
        let slope = |x: f32, _y: f32, _from: f32| Some(0.1 * x);
        // the player reports a height 3 m over our ground, and is 300 m away after 5 s
        let player = |t: f64| (Pose { pos: [if t < 5.0 { 0.0 } else { 300.0 }, 0.0, if t < 5.0 { 1.0 } else { 34.0 }], heading: 0.0, vel: [0.0; 3] }, false);
        let s = walk(10.0, &player, &slope, [0.0, 0.0, PED_ORIGIN], LINK.0, LINK.1, LINK.2, 3);
        assert_eq!(s.snaps, 1, "{s:?}");
        assert!((s.end[0] - 300.0).abs() < 0.7 && (s.end[2] - 31.0).abs() < 0.1, "stood on our ground there: {s:?}");
    }

    #[test]
    fn a_snapped_puppet_is_stood_on_our_ground_within_reason() {
        let at = |z: f32| Pose { pos: [5.0, 5.0, z], heading: 0.0, vel: [0.0; 3] };
        let flat = |_x: f32, _y: f32, from: f32| (from >= 10.0).then_some(10.0);
        assert_eq!(spot(&at(11.0), false, &flat)[2], 11.0, "the same ground in both worlds");
        assert_eq!(spot(&at(14.0), false, &flat)[2], 11.0, "our ground is 3 m lower: on it");
        assert_eq!(spot(&at(40.0), false, &flat)[2], 40.0, "far above any ground of ours (a roof we do not have): as told");
        assert_eq!(spot(&at(6.0), false, &flat)[2], 11.0, "our ground is above: on it");
        assert_eq!(spot(&at(-20.0), false, &flat)[2], -20.0, "nothing near: as told");
        assert_eq!(spot(&at(14.0), true, &flat)[2], 14.0, "in the air: its own height");
        let none = |_x: f32, _y: f32, _from: f32| None;
        assert_eq!(spot(&at(14.0), false, &none)[2], 14.0, "no ground known (far away): as told");
    }

    #[test]
    fn a_height_error_alone_snaps_only_past_the_hard_limit() {
        let none = |_x: f32, _y: f32, _from: f32| None;
        let t0 = Instant::now();
        let p = |z: f32| Pose { pos: [0.0, 0.0, z], heading: 0.0, vel: [0.0; 3] };
        // grounded, 25 m off for a minute, no ground of ours at its player's height: never touched
        let mut w = Walk::default();
        for i in 0..6000 {
            let out = plan(&mut w, t0 + Duration::from_millis(i * 10), [0.0; 3], p(25.0), false, false, 0, &none);
            assert!(out.place.is_none() && !out.snapped);
        }
        // in the air 25 m up: carried, a part of the way per tick
        let out = plan(&mut w, t0 + Duration::from_millis(60_010), [0.0; 3], p(25.0), true, false, 0, &none);
        let (pos, ..) = out.place.unwrap();
        assert!(!out.snapped && out.lift_began && pos[2] > 0.0 && pos[2] <= 0.4, "{out:?}");
        // 31 m off: a teleport, in the air or not (a puppet waits 40 m under the car its player
        // drives; when the player gets out it is on the spot at once)
        for air in [true, false] {
            let mut w = Walk::default();
            let out = plan(&mut w, t0, [0.0; 3], p(31.0), air, false, 0, &none);
            assert!(out.snapped && w.snaps == 1);
        }
        let ground = |_x: f32, _y: f32, from: f32| (from >= 9.0).then_some(9.0);
        let mut w = Walk::default();
        let out = plan(&mut w, t0, [0.0, 0.0, -30.0], p(10.0), false, false, 0, &ground);
        assert_eq!(out.place.map(|x| x.0), Some([0.0, 0.0, 10.0]), "from under the car onto the ground");
    }

    #[test]
    fn a_running_puppet_gets_more_room_before_it_is_put_on_the_spot() {
        assert_eq!(snap_at(0.0), SNAP_AT);
        assert_eq!(snap_at(1.5), SNAP_AT, "walking: the hard limit");
        assert!((snap_at(4.5) - 6.75).abs() < 1e-3, "running");
        assert_eq!(snap_at(40.0), 12.0, "never more than 12 m");
        // and it runs faster to close the gap
        assert!(catch_up(2.0, 3.0) > 2.9 && catch_up(1.0, 0.5) == 1.0);
    }

    #[test]
    fn a_refused_or_early_shot_stays_owed() {
        let ms = Duration::from_millis;
        let gap = PUPPET_SHOT_EVERY;
        let ready = Some(ms(1000));
        let z = Duration::ZERO;
        // nothing owed, or the last shot was a moment ago
        assert_eq!(shot_step(0, None, gap, true, ready, ready, None, z), ShotStep::Wait);
        assert_eq!(shot_step(3, Some(ms(20)), gap, true, ready, ready, None, z), ShotStep::Wait);
        // the weapon just came up, or the aim was just given again: the shot waits, it is not lost
        assert_eq!(shot_step(3, None, gap, true, Some(ms(100)), Some(ms(100)), None, z), ShotStep::Wait);
        assert_eq!(shot_step(3, None, gap, true, ready, Some(ms(100)), None, z), ShotStep::Wait, "an aim given again starts the task over");
        assert_eq!(shot_step(3, Some(gap), gap, true, ready, Some(AIM_SETTLE), None, z), ShotStep::Fire);
        // not aiming: given up
        assert_eq!(shot_step(3, None, gap, false, None, None, Some(ms(10)), z), ShotStep::Forget);
        // run and raise: the weapon comes up for the burst, the shots wait for it a moment
        assert_eq!(shot_step(3, None, gap, false, None, None, Some(ms(10)), SHOT_WAIT), ShotStep::Wait);
        assert_eq!(shot_step(3, None, gap, false, None, None, Some(SHOT_WAIT), SHOT_WAIT), ShotStep::Forget);
    }

    fn armed(speed: f32, aim: u8) -> PlayerState {
        PlayerState { pos: [0.0; 3], heading: 0.0, vel: [speed, 0.0, 0.0], mv: Move::from_speed(speed), air: false, anim: 0, health: 200, weapon: 0x1234, vehicle: 0, outfit: 0, ride: 0, seat: -1, aim, aim_at: [10.0, 0.0, 0.0], shots: 0, t: 0 }
    }

    #[test]
    fn a_player_held_up_counts_as_in_the_air() {
        assert!(off_ground(true, None) && off_ground(true, Some(1.0)), "the game's answer stands");
        assert!(!off_ground(false, Some(1.0)) && !off_ground(false, Some(2.0)), "standing and on stairs");
        assert!(off_ground(false, Some(24.4)), "trainer flight: the game says no");
        assert!(!off_ground(false, None), "no ground found: the game's answer alone");
    }

    #[test]
    fn the_round_13_rule_is_unchanged() {
        // standing: up whenever the player aims; walking: only to fire; running: never
        assert!(aim_wanted(0, &armed(0.0, 1), false, 0));
        assert!(!aim_wanted(0, &armed(1.4, 1), false, 0));
        assert!(aim_wanted(0, &armed(1.4, 2), false, 0));
        assert!(!aim_wanted(0, &armed(4.5, 2), false, 3), "a run: the shots were given up");
        assert!(!aim_wanted(0, &armed(0.0, 1), true, 0), "catching up");
        assert!(!aim_wanted(0, &armed(0.0, 0), false, 0) && !aim_wanted(0, &PlayerState { weapon: 0, ..armed(0.0, 2) }, false, 0));
        assert!(!fell_behind(0, false, 2.4) && fell_behind(0, false, 2.6));
        assert!(fell_behind(0, true, 1.0) && !fell_behind(0, true, 0.7), "down until the gap is closed");
        assert_eq!(snap_room(0, 1.4, true), SNAP_AT, "no extra room");
        assert_eq!(armed_rule_setting(Some("0")), 0);
        assert_eq!(armed_rule_setting(Some(" 0 ")), 0);
    }

    #[test]
    fn run_and_raise_fires_at_any_speed_and_travels_like_an_unarmed_puppet() {
        assert_eq!(armed_rule_setting(Some(" 1 ")), 1);
        assert_eq!(armed_rule_setting(None), 1, "the default since round 19");
        assert_eq!(armed_rule_setting(Some("on")), 1);
        // standing: as before
        assert!(aim_wanted(1, &armed(0.0, 1), false, 0));
        // on the move the weapon stays down while the player only aims
        assert!(!aim_wanted(1, &armed(1.4, 1), false, 0));
        assert!(!aim_wanted(1, &armed(4.5, 1), false, 0));
        // and comes up for a burst, at a walk and at a run, while shots are owed too
        assert!(aim_wanted(1, &armed(1.4, 2), false, 0));
        assert!(aim_wanted(1, &armed(4.5, 2), false, 0), "a run no longer loses the shots");
        assert!(aim_wanted(1, &armed(4.5, 1), false, 2), "the last shots of a burst");
        // never unarmed, never without an aim point, not while catching up
        assert!(!aim_wanted(1, &PlayerState { weapon: 0, ..armed(0.0, 2) }, false, 3));
        assert!(!aim_wanted(1, &armed(4.5, 0), false, 3));
        assert!(!aim_wanted(1, &armed(1.4, 2), true, 3));
        // it may trail further before the weapon goes down, and has the room to close the gap
        assert!(!fell_behind(1, false, 3.0) && fell_behind(1, false, AIM_BEHIND_RUN + 0.1));
        assert!(fell_behind(1, true, 1.0) && !fell_behind(1, true, 0.7));
        assert_eq!(snap_room(1, 1.4, true), AIM_ROOM);
        assert_eq!(snap_room(1, 1.4, false), SNAP_AT, "only after aiming");
        assert_eq!(snap_room(1, 8.0, true), 12.0, "a sprint's own room is more");
        assert!(AIM_BEHIND_RUN + 2.0 < AIM_ROOM, "room left to lower the weapon and start running");
    }

    #[test]
    fn catch_up_matches_the_players_speed() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.02;
        // the blend follows the speed without steps
        assert!(near(blend_for(1.4), 1.0) && near(blend_for(4.0), 2.0) && near(blend_for(6.5), 3.0));
        assert!(near(blend_for(0.2), 0.6) && near(blend_for(20.0), 3.0));
        let mut last = blend_for(0.0);
        for k in 0..=70 {
            let b = blend_for(k as f32 * 0.1);
            assert!(b >= last - 1e-4 && b - last < 0.08, "{k}: {last} -> {b}");
            last = b;
        }
        // on the spot: the player's own pace
        assert_eq!(chase(1.4, 0.0), (1, blend_for(1.4)));
        assert_eq!(chase(4.5, 0.3), (2, blend_for(4.5)));
        // behind: faster by what closes the gap in CHASE_IN s
        let (pace, blend) = chase(1.4, 3.5);
        assert!(pace == 2 && near(blend, blend_for(1.4 + 3.0 / CHASE_IN)), "a walker 3.5 m behind runs: {pace} {blend}");
        assert!(chase(1.4, 1.0).1 > blend_for(1.4) && chase(1.4, 1.0).1 < 1.3, "a small gap is a slightly brisker walk");
        assert!(near(chase(4.5, 6.0).1, 3.0), "never more than a sprint");
        assert!(chase(1.4, 2.0).1 > catch_up(pace_of(1.4).1, 2.0), "quicker than the old soft band for a walker");
        // a standing player's puppet short of its spot walks or runs the rest
        assert_eq!(chase(0.0, 1.0).0, 1);
        assert_eq!(chase(0.0, 5.0).0, 2);
    }

    #[test]
    fn shots_are_counted_from_the_players_counter() {
        assert_eq!(shots_owed(0, None, 7), 0, "the first state seen is where the count starts");
        assert_eq!(shots_owed(0, Some(7), 7), 0);
        assert_eq!(shots_owed(1, Some(7), 9), 3, "states lost in between do not lose their shots");
        assert_eq!(shots_owed(0, Some(250), 3), 9, "the counter wraps");
        assert_eq!(shots_owed(8, Some(0), 5), MAX_SHOTS_DUE);
        assert_eq!(shots_owed(2, Some(100), 20), 2, "a jump is not a burst to replay");
    }

    #[test]
    fn a_firing_puppet_keeps_its_aim_order() {
        let ms = Duration::from_millis;
        // not firing: a metre of movement or 700 ms
        assert!(aim_again_standing(1.5, Some(ms(100)), false));
        assert!(aim_again_standing(0.0, Some(ms(800)), false));
        assert!(!aim_again_standing(0.5, Some(ms(100)), false));
        // firing: the same changes leave the running aiming task alone
        assert!(!aim_again_standing(1.5, Some(ms(100)), true));
        assert!(!aim_again_standing(0.0, Some(ms(800)), true));
        assert!(aim_again_standing(AIM_MOVE_FIRING + 0.1, Some(ms(100)), true), "a clearly new target");
        assert!(aim_again_standing(0.0, Some(AIM_AGAIN_FIRING + ms(1)), true));
        assert!(aim_again_standing(0.0, None, true));
    }

    #[test]
    fn a_host_cannot_have_us_make_story_leads_as_its_people() {
        assert!(!mirror_ped_ok(0xfbf1_dae4_1545_b75d));
        assert!(!mirror_ped_ok(0x6b13_b6b4_3f95_9856));
        assert!(!mirror_ped_ok(0));
        assert!(mirror_ped_ok(NEUTRAL_KEY));
    }

    #[test]
    fn the_shot_gap_setting_has_limits() {
        let d = PUPPET_SHOT_EVERY.as_millis() as u32;
        assert_eq!(shot_gap_setting(None), d);
        assert_eq!(shot_gap_setting(Some(" 150 ")), 150);
        assert_eq!(shot_gap_setting(Some("5")), d);
        assert_eq!(shot_gap_setting(Some("fast")), d);
    }

    #[test]
    fn aim_point_follows_the_camera() {
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        // yaw 0 looks north (+y), yaw 90 west (-x), pitch 90 straight up
        assert!(near(aim_point([1.0, 2.0, 3.0], [0.0, 0.0, 0.0]), [1.0, 2.0 + AIM_REACH, 3.0]));
        assert!(near(aim_point([0.0; 3], [0.0, 0.0, 90.0]), [-AIM_REACH, 0.0, 0.0]));
        assert!(near(aim_point([0.0; 3], [90.0, 0.0, 0.0]), [0.0, 0.0, AIM_REACH]));
    }
}
