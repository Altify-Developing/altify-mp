//! The pass: one slow Argon2id derivation (fixed app salt) gives three things:
//! - the host's iroh secret key, so everyone with the pass knows the host's node id and can dial it;
//! - the room id, used by the LAN probe;
//! - the XChaCha20-Poly1305 key every game frame is sealed with (fresh random nonce, room id as
//!   associated data). The iroh connection is encrypted on its own (QUIC TLS, a random key per
//!   joiner); this inner layer means only people with the pass can read or forge game frames,
//!   whichever relay or path carries them. A wrong pass gives another node id and another key.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

pub const MIN_PASS: usize = 8;
pub const MAX_PASS: usize = 128;
/// v2 with protocol 5 (the stronger Argon2 cost): a pass gives other keys than under v1.
const SALT: &[u8] = b"altify-mp/v2/pass";
const NONCE: usize = 24;
/// Bytes a sealed frame adds: the nonce and the tag.
pub const OVERHEAD: usize = NONCE + 16;

#[derive(Clone)]
pub struct Keys {
    room: [u8; 16],
    host_secret: [u8; 32],
    aead: XChaCha20Poly1305,
}

/// Whether a pass is acceptable: 8..=128 characters, no control characters, and not one of the
/// passes everybody picks. The pass is also the host's address: two unrelated parties on the same
/// pass find each other's host, and a common pass is the first thing anyone guesses.
pub fn check_pass(pass: &str) -> Result<(), String> {
    let n = pass.chars().count();
    if n < MIN_PASS {
        return Err(format!("the pass needs at least {MIN_PASS} characters (type /host alone for a strong one)"));
    }
    if pass.len() > MAX_PASS {
        return Err(format!("the pass is longer than {MAX_PASS} bytes"));
    }
    if pass.chars().any(char::is_control) {
        return Err("the pass has control characters".into());
    }
    if is_common(pass) {
        return Err("that pass is too common: other parties pick it too and would land in your world, and it is guessed first. Pick a longer unusual one, or type /host alone for a strong one".into());
    }
    Ok(())
}

/// Letters left once digits and symbols are taken out, that make a pass common on their own.
const COMMON_WORDS: &[&str] = &[
    "", "password", "passwrd", "pasword", "passwort", "pass", "passcode", "mypass", "mypassword", "qwerty", "qwertz", "azerty", "asdf", "zxcv", "qazwsx", "zaq", "letmein", "iloveyou", "love", "welcome",
    "monkey", "dragon", "football", "baseball", "soccer", "sunshine", "princess", "shadow", "master", "superman", "batman", "trustno", "admin", "login", "abc", "hello", "freedom", "whatever", "starwars",
    "pokemon", "minecraft", "fortnite", "gta", "gtavi", "gtav", "gtasix", "gtaonline", "grandtheftauto", "grandtheft", "vicecity", "leonida", "lucia", "jason", "rockstar", "altify", "worldsmith",
    "multiplayer", "party", "friends", "friend", "secret", "changeme", "test", "testing", "lol", "lmao", "game", "gamer", "games", "player", "host", "join", "server", "letsplay", "letsgo", "default",
];

/// The pass everyone types first: one letter or two over and over, a row of the keyboard, a run
/// like 12345678, a short unit repeated, a short number, or a well known word with digits around it.
pub fn is_common(pass: &str) -> bool {
    let p = pass.to_lowercase();
    let chars: Vec<char> = p.chars().collect();
    let mut distinct = chars.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() <= 2 {
        return true;
    }
    // a unit repeated: "gta6gta6", "abcabcabc"
    let n = chars.len();
    if (1..=n / 2).any(|u| n % u == 0 && chars.chunks(u).all(|c| c == &chars[..u])) {
        return true;
    }
    let alnum: String = p.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let b = alnum.as_bytes();
    // runs: "12345678", "abcdefgh", "87654321"
    if b.len() >= 4 && (b.windows(2).all(|w| w[1] == w[0].wrapping_add(1)) || b.windows(2).all(|w| w[0] == w[1].wrapping_add(1))) {
        return true;
    }
    // keyboard rows and columns, either way round
    const ROWS: [&str; 4] = ["1234567890qwertyuiopasdfghjklzxcvbnm", "1qaz2wsx3edc4rfv5tgb6yhn7ujm8ik9ol0p", "qwertzuiopasdfghjklyxcvbnm", "azertyuiopqsdfghjklmwxcvbn"];
    let rev: String = alnum.chars().rev().collect();
    if alnum.len() >= 6 && ROWS.iter().any(|r| r.contains(alnum.as_str()) || r.contains(rev.as_str())) {
        return true;
    }
    // no letters at all (dates, pins, phone numbers) or a well known word with digits around it
    let letters: String = p.chars().filter(|c| c.is_alphabetic()).collect();
    COMMON_WORDS.contains(&letters.as_str())
}

/// A pass that is accepted but easy to guess for someone who learns the host's address (it is
/// public while hosting): a word for the player, or None.
pub fn weak_pass_note(pass: &str) -> Option<&'static str> {
    let pool: u32 = [
        (pass.chars().any(|c| c.is_ascii_lowercase()), 26),
        (pass.chars().any(|c| c.is_ascii_uppercase()), 26),
        (pass.chars().any(|c| c.is_ascii_digit()), 10),
        (pass.chars().any(|c| !c.is_ascii_alphanumeric()), 33),
    ]
    .iter()
    .filter(|c| c.0)
    .map(|c| c.1)
    .sum();
    let bits = pass.chars().count() as f64 * f64::from(pool.max(2)).log2();
    (pass.chars().count() < 12 || bits < 60.0).then_some("this pass is short: anyone who sees your host's address can try to guess it, and other parties may pick it too. Four or more random words are safer (/host alone makes some)")
}

/// Words for passes made by `/host` with no pass: short, plain and easy to say out loud.
const WORDS: [&str; 256] = [
    "able", "arch", "area", "army", "atom", "aunt", "baby", "back", "bake", "ball", "band", "bank", "barn", "base", "bath", "beam", "bean", "bear", "bell", "belt", "bend",
    "bike", "bird", "bite", "blue", "boat", "body", "bold", "bolt", "bone", "book", "boot", "born", "bowl", "brave", "bread", "brick", "brush", "cake", "calm", "camp", "cane", "cape", "card",
    "cart", "cash", "cave", "chef", "chip", "city", "clay", "cliff", "clock", "cloud", "coal", "coat", "code", "coin", "cold", "cook", "cool", "copy", "corn", "cove", "crab", "crow", "cube",
    "cup", "dark", "dawn", "deer", "desk", "dish", "dock", "door", "dove", "draw", "dream", "drum", "duck", "dune", "dust", "eagle", "earth", "east", "echo", "edge", "elk", "elm", "ember",
    "epic", "fair", "fall", "farm", "fern", "film", "fire", "fish", "flag", "flame", "flute", "foam", "fog", "folk", "fork", "fort", "fox", "frog", "fruit", "gale", "gate", "gem", "gift", "glow",
    "goat", "gold", "golf", "grape", "grass", "gull", "hail", "hall", "hand", "harp", "hat", "hawk", "heart", "hill", "hive", "home", "honey", "hook", "horn", "horse", "house", "ice", "idea", "inch",
    "iron", "ivy", "jade", "jam", "jar", "jazz", "jeep", "jelly", "jet", "juice", "jump", "kite", "kiwi", "knee", "knot", "lake", "lamp", "lava", "leaf", "lemon", "lily", "lime", "lion",
    "lock", "loft", "lunar", "mango", "maple", "marsh", "mask", "meadow", "melon", "mesa", "mint", "mist", "moon", "moss", "moth", "nest", "net", "noon", "nut", "oak", "oasis", "ocean", "olive",
    "onion", "opal", "orbit", "otter", "owl", "palm", "panda", "paper", "park", "peach", "pearl", "pepper", "piano", "pier", "pine", "pizza", "plum", "pond", "pony", "pool", "port", "quail", "queen", "quiet",
    "quilt", "radio", "rain", "ranch", "raven", "reef", "rice", "ring", "river", "road", "robin", "rock", "roof", "rope", "rose", "ruby", "sail", "salt", "sand", "scarf", "seal", "shell", "ship", "silk",
    "sky", "snow", "sock", "soup", "spark", "star", "stone", "storm", "sugar", "sun", "swan", "table", "taco", "tiger", "toast", "tulip", "tuna", "vase", "wave", "whale", "wind", "wolf", "yard", "zebra",
];

/// Words in a made pass: 5 of 256 is 40 bits, years of guessing at the Argon2 cost per guess.
pub const MADE_WORDS: usize = 5;

/// A strong pass that is easy to read out: random words joined by dashes.
pub fn make_pass() -> String {
    let mut b = [0u8; MADE_WORDS];
    getrandom::fill(&mut b).expect("no OS randomness");
    b.iter().map(|&i| WORDS[usize::from(i)]).collect::<Vec<_>>().join("-")
}

/// Argon2id cost: RFC 9106's second recommended setting (64 MiB, 3 passes; one lane, as the
/// crate runs lanes one after another anyway). The host's node id is public while it hosts and the
/// salt has to be fixed (a joiner has nothing but the pass), so every guess at a pass costs this.
/// Protocol 4 used 19 MiB and 2 passes, OWASP's floor for stored passwords.
pub const KDF_MIB: u32 = 64;
pub const KDF_PASSES: u32 = 3;

/// The last few passes derived and their keys: a rejoin, or the LAN probe and the dial, need not
/// pay the cost again.
static CACHE: std::sync::Mutex<Vec<(String, Keys)>> = std::sync::Mutex::new(Vec::new());

impl Keys {
    /// Slow on purpose (a few hundred ms optimised): run it off the game threads.
    pub fn derive(pass: &str) -> Result<Keys, String> {
        check_pass(pass)?;
        let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, k)) = cache.iter().find(|(p, _)| p == pass) {
            return Ok(k.clone());
        }
        let k = Self::derive_uncached(pass)?;
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push((pass.to_string(), k.clone()));
        Ok(k)
    }

    fn derive_uncached(pass: &str) -> Result<Keys, String> {
        let params = argon2::Params::new(KDF_MIB * 1024, KDF_PASSES, 1, Some(80)).map_err(|e| e.to_string())?;
        let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = [0u8; 80];
        a.hash_password_into(pass.as_bytes(), SALT, &mut out).map_err(|e| e.to_string())?;
        let mut room = [0u8; 16];
        room.copy_from_slice(&out[32..48]);
        let mut host_secret = [0u8; 32];
        host_secret.copy_from_slice(&out[48..]);
        let aead = XChaCha20Poly1305::new_from_slice(&out[..32]).map_err(|e| e.to_string())?;
        out.fill(0);
        Ok(Keys { room, host_secret, aead })
    }

    /// The room id, 32 hex digits.
    pub fn room(&self) -> String {
        self.room.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn room_bytes(&self) -> [u8; 16] {
        self.room
    }

    /// The host's iroh secret key bytes (ed25519 seed).
    pub fn host_secret(&self) -> [u8; 32] {
        self.host_secret
    }

    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        self.seal_for(plain, &[])
    }

    /// None when the frame was not sealed with this pass (or was changed on the way).
    pub fn open(&self, data: &[u8]) -> Option<Vec<u8>> {
        self.open_for(data, &[])
    }

    /// Sealed for one context only (the associated data is the room id and `ctx`): the joiner's
    /// hello is bound to both ends of its connection, so it proves the pass and is worth nothing
    /// on any other connection.
    pub fn seal_for(&self, plain: &[u8], ctx: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).expect("no OS randomness");
        let aad = [&self.room[..], ctx].concat();
        let ct = self.aead.encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &aad }).expect("seal");
        let mut out = Vec::with_capacity(NONCE + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    pub fn open_for(&self, data: &[u8], ctx: &[u8]) -> Option<Vec<u8>> {
        if data.len() < OVERHEAD {
            return None;
        }
        let (nonce, ct) = data.split_at(NONCE);
        let aad = [&self.room[..], ctx].concat();
        self.aead.decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &aad }).ok()
    }
}

/// A random u64 (host instance numbers).
pub fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("no OS randomness");
    u64::from_le_bytes(b)
}

/// A random u32 (session ids).
pub fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("no OS randomness");
    u32::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room id of "kdf cost pass 1" under protocol 5's keys.
    const KNOWN_ROOM_PREFIX: &str = "6f323496";

    #[test]
    fn same_pass_same_room_and_key() {
        let (a, b) = (Keys::derive("correct horse").unwrap(), Keys::derive("correct horse").unwrap());
        assert_eq!(a.room(), b.room());
        assert_eq!(a.room().len(), 32);
        assert_eq!(a.host_secret(), b.host_secret());
        assert_ne!(&a.host_secret()[..16], &a.room_bytes()[..], "independent parts");
        let sealed = a.seal(b"hello");
        assert_eq!(b.open(&sealed).as_deref(), Some(&b"hello"[..]));
        assert_ne!(a.seal(b"hello"), sealed, "fresh nonce each time");
    }

    #[test]
    fn wrong_pass_cannot_read_or_forge() {
        let (a, w) = (Keys::derive("correct horse").unwrap(), Keys::derive("correct horsf").unwrap());
        assert_ne!(a.room(), w.room());
        assert_ne!(a.host_secret(), w.host_secret());
        assert_eq!(w.open(&a.seal(b"secret")), None);
        let mut t = a.seal(b"secret");
        let last = t.len() - 1;
        t[last] ^= 1;
        assert_eq!(a.open(&t), None, "tampered");
        assert_eq!(a.open(&[0; 10]), None, "short");
    }

    #[test]
    fn passes_are_checked() {
        assert!(check_pass("short").is_err());
        assert!(check_pass("eight ch").is_ok());
        assert!(check_pass("tab\there!").is_err());
        assert!(check_pass(&"x".repeat(129)).is_err());
        assert!(Keys::derive("1234567").is_err());
    }

    #[test]
    fn the_kdf_cost_is_the_current_guidance_and_cached() {
        // RFC 9106 section 4, second recommended option: 64 MiB, t = 3
        assert!(KDF_MIB >= 64 && KDF_PASSES >= 3);
        let a = Keys::derive_uncached("kdf cost pass 1").unwrap();
        let b = Keys::derive("kdf cost pass 1").unwrap();
        assert!(CACHE.lock().unwrap().iter().any(|(p, _)| p == "kdf cost pass 1"), "kept for the next derive");
        let c = Keys::derive("kdf cost pass 1").unwrap();
        assert_eq!((a.room(), a.host_secret()), (c.room(), c.host_secret()));
        assert_eq!(b.room(), c.room());
        // a fixed known answer: a change of parameters or salt is a protocol change
        assert_eq!(&a.room()[..8], KNOWN_ROOM_PREFIX, "update proto::VERSION when the pass keys change");
    }

    #[test]
    fn common_passes_are_refused_with_a_reason() {
        for p in ["12345678", "123456789", "87654321", "password", "Password1!", "passw0rd", "qwertyuiop", "asdfghjkl", "1qaz2wsx3edc", "aaaaaaaa", "abababab", "gta6gta6", "abcabcabc", "abcdefgh", "GTA6 2026", "vicecity2026", "letmein123", "20261231", "!!!!!!!!", "0612345678", "iloveyou", "Grand Theft Auto"] {
            let e = check_pass(p).expect_err(p);
            assert!(e.contains("too common"), "{p}: {e}");
        }
        for p in ["eight ch", "correct horse battery", "test pass 123", "my long pass", "bad network pass", "lan pass 123", "Bobs Party Bus 77", "otter-moon-cliff-salt-ruby"] {
            assert!(check_pass(p).is_ok(), "{p}");
        }
    }

    #[test]
    fn short_passes_get_a_note_and_made_passes_do_not() {
        assert!(weak_pass_note("gta6party").is_some());
        assert!(weak_pass_note("eight ch").is_some());
        assert!(weak_pass_note("correct horse battery staple").is_none());
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let p = make_pass();
            assert_eq!(p.split('-').count(), MADE_WORDS, "{p}");
            assert!(check_pass(&p).is_ok(), "{p}");
            assert!(weak_pass_note(&p).is_none(), "{p}");
            seen.insert(p);
        }
        assert!(seen.len() > 195, "random: {}", seen.len());
        let mut w = WORDS.to_vec();
        w.sort_unstable();
        w.dedup();
        assert_eq!(w.len(), 256, "256 different words, one per byte");
        assert!(WORDS.iter().all(|w| w.len() >= 3 && w.bytes().all(|b| b.is_ascii_lowercase())));
    }
}
