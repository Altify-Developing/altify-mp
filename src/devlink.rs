//! The dev link: `/mpdev` notes, `/mpdiag` snapshots and the build line each side sends on join,
//! carried as `proto::Msg::Dev` for the maintainers' debugging. Everything received is text for
//! a log file beside the plugin (`altify_mp-devlink.log`) and one chat line: it is never run,
//! never read as a command and never acted on (the one answer, a snapshot to `/mpdiag`, is ours,
//! whatever the asker wrote).

use crate::proto::{DevKind, MAX_DEV, MAX_DEV_PARTS, text_ok};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The log file, beside the plugin.
pub const LOG_FILE: &str = "altify_mp-devlink.log";
/// Past this size the log is moved to `.old` (one generation) and started again.
pub const LOG_MAX: u64 = 4 << 20;
/// The time between two dev link messages we send (5 a second, the receivers' rate).
pub const SEND_EVERY: Duration = Duration::from_millis(200);
/// One snapshot per asker in this long: a flood of `/mpdiag` gets one answer.
pub const ANSWER_EVERY: Duration = Duration::from_secs(10);
/// At most this many messages wait to go out; more are dropped and counted.
pub const QUEUE_MAX: usize = 64;
/// The longest chat line made from received text.
pub const CHAT_MAX: usize = 160;

/// One line of received text, safe for a log line or the chat: control, zero-width and direction
/// characters become a space or go, runs of spaces are kept as they came, and it is cut to `max`
/// bytes on a char boundary.
pub fn sanitize_line(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max));
    for c in s.chars() {
        let c = if c.is_control() { ' ' } else { c };
        if !text_ok(c.encode_utf8(&mut [0; 4])) {
            continue;
        }
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out.trim_end().to_string()
}

/// Text we send: each line cleaned (no control or direction characters), lines joined by `\n`.
pub fn sanitize_text(s: &str) -> String {
    s.lines().map(|l| sanitize_line(l, usize::MAX)).collect::<Vec<_>>().join("\n")
}

/// Splits `text` into parts of at most `max` bytes (on line ends where it can, else on a char
/// boundary), at most `parts` of them; what does not fit is left out and said in the last part.
pub fn chunk(text: &str, max: usize, parts: usize) -> Vec<String> {
    const CUT: &str = "\n[cut: the rest did not fit]";
    let (max, parts) = (max.max(CUT.len() + 4), parts.clamp(1, usize::from(MAX_DEV_PARTS)));
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if out.len() + 1 == parts && rest.len() > max {
            // the last part: as much as fits, and the note
            let mut end = max - CUT.len();
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            out.push(format!("{}{CUT}", &rest[..end]));
            return out;
        }
        if rest.len() <= max {
            out.push(rest.to_string());
            break;
        }
        let mut end = max;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        // a line end in the second half of the part, so lines stay whole where they can
        if let Some(nl) = rest[..end].rfind('\n').filter(|&nl| nl >= end / 2) {
            end = nl + 1;
        }
        out.push(rest[..end].trim_end_matches('\n').to_string());
        rest = &rest[end..];
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// The UTC time of `t` as `2026-12-12T20:31:05Z`.
pub fn utc_stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

pub fn kind_label(k: DevKind) -> &'static str {
    match k {
        DevKind::Note => "note",
        DevKind::Ask => "asked for a diagnostic snapshot",
        DevKind::Diag => "diag",
        DevKind::Build => "build",
    }
}

/// Our build as the line sent on join: `Altify MP 0.2.4 protocol 6 dll 1a2b3c4d5e6f`.
pub fn build_line(version: &str, protocol: u8, dll_sha: Option<&str>) -> String {
    let sha = dll_sha.map_or("unknown".to_string(), |s| s.chars().take(12).collect());
    format!("Altify MP {version} protocol {protocol} dll {sha}")
}

/// A log entry: one line (UTC time, sender name and slot, the sender's build line as it sent it,
/// the kind and the text), and for a snapshot part every line of it below, indented.
pub fn log_entry(stamp: &str, name: &str, slot: u8, build: Option<&str>, kind: DevKind, part: (u8, u8), text: &str) -> String {
    let name = sanitize_line(name, 64);
    let build = build.map_or("build unknown".to_string(), |b| sanitize_line(b, 80));
    match kind {
        DevKind::Diag => {
            let mut s = format!("{stamp} {name} #{slot} [{build}] diag part {}/{}", part.0 + 1, part.1);
            for l in text.split('\n') {
                s.push_str("\n    | ");
                s.push_str(&sanitize_line(l, MAX_DEV));
            }
            s
        }
        _ => format!("{stamp} {name} #{slot} [{build}] {}: {}", kind_label(kind), sanitize_line(&text.replace('\n', " / "), MAX_DEV)),
    }
}

/// Appends an entry to the log in `dir` (moved to `.old` past LOG_MAX). Errors are the caller's
/// to count; nothing here panics.
pub fn append(dir: &Path, entry: &str) -> std::io::Result<()> {
    let path = dir.join(LOG_FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(f, "{entry}")
}

/// Where the log goes: beside the plugin, or the temp folder when that cannot be known (tests).
pub fn log_dir() -> PathBuf {
    crate::workshop::plugins_dir().unwrap_or_else(std::env::temp_dir)
}

/// The last lines we logged that report an error or a failure, for a diagnostic snapshot.
static RECENT_ERRORS: std::sync::Mutex<VecDeque<(SystemTime, String)>> = std::sync::Mutex::new(VecDeque::new());
const ERRORS_KEPT: usize = 8;

/// Every line the plugin logs passes here: the errors are kept (the last few).
pub fn note_log(text: &str) {
    let l = text.to_ascii_lowercase();
    if l.contains("error") || l.contains("could not") || l.contains("failed") {
        let mut q = RECENT_ERRORS.lock().unwrap_or_else(|p| p.into_inner());
        q.push_back((SystemTime::now(), sanitize_line(text, 300)));
        while q.len() > ERRORS_KEPT {
            q.pop_front();
        }
    }
}

/// The kept error lines, oldest first, with their UTC time.
pub fn recent_errors() -> Vec<String> {
    RECENT_ERRORS.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|(t, l)| format!("{} {l}", utc_stamp(*t))).collect()
}

/// A message waiting to go out.
#[derive(Clone, Debug, PartialEq)]
pub struct Out {
    pub to: u8,
    pub kind: DevKind,
    pub id: u16,
    pub part: u8,
    pub parts: u8,
    pub text: String,
}

/// What we send, paced at SEND_EVERY, at most QUEUE_MAX waiting (the excess is counted).
#[derive(Debug, Default)]
pub struct Outbox {
    queue: VecDeque<Out>,
    next: Option<Instant>,
    pub dropped: u32,
}

impl Outbox {
    /// Queues a text in as many parts as it needs. False when the queue had no room for all.
    pub fn push(&mut self, to: u8, kind: DevKind, id: u16, text: &str) -> bool {
        let parts = chunk(text, MAX_DEV, usize::from(MAX_DEV_PARTS));
        if self.queue.len() + parts.len() > QUEUE_MAX {
            self.dropped += 1;
            return false;
        }
        let n = parts.len() as u8;
        for (i, t) in parts.into_iter().enumerate() {
            self.queue.push_back(Out { to, kind, id, part: i as u8, parts: n, text: t });
        }
        true
    }
    /// The next message due now, if any.
    pub fn due(&mut self, now: Instant) -> Option<Out> {
        if self.next.is_some_and(|t| now < t) {
            return None;
        }
        let o = self.queue.pop_front()?;
        self.next = Some(now + SEND_EVERY);
        Some(o)
    }
    pub fn clear(&mut self) {
        self.queue.clear();
        self.next = None;
    }
    pub fn len(&self) -> usize {
        self.queue.len()
    }
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::dev_text_ok;

    #[test]
    fn received_text_is_cleaned_for_the_log_and_the_chat() {
        assert_eq!(sanitize_line("hi\x07 there\r\n\x1b[31mred", 100), "hi  there   [31mred");
        assert_eq!(sanitize_line("a\u{202e}b\u{200b}c", 100), "abc", "direction and zero-width characters go");
        assert_eq!(sanitize_line("ééé", 5), "éé", "cut on a char boundary");
        assert_eq!(sanitize_line("  trailing  \t", 100), "  trailing");
        assert_eq!(sanitize_text("one\r\ntwo\x00\nthree"), "one\ntwo\nthree");
        assert!(dev_text_ok(&sanitize_text("x\u{2066}y\n\tz")));
    }

    #[test]
    fn long_text_is_chunked_on_lines_and_char_boundaries() {
        let lines: Vec<String> = (0..200).map(|i| format!("line {i:03} {}", "é".repeat(20))).collect();
        let text = lines.join("\n");
        let parts = chunk(&text, 1000, 16);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.len() <= 1000 && dev_text_ok(p)));
        assert!(parts.iter().all(|p| p.starts_with("line ")), "parts start on a line: {:?}", parts.iter().map(|p| &p[..10]).collect::<Vec<_>>());
        assert_eq!(parts.join("\n"), text, "nothing lost when it fits");
        // one long line: char boundaries
        let one = "é".repeat(2000);
        let parts = chunk(&one, 1001, 16);
        assert!(parts.iter().all(|p| p.len() <= 1001));
        assert_eq!(parts.concat(), one);
        // too much: the last part says so, and the count holds
        let huge = "x".repeat(MAX_DEV * 20);
        let parts = chunk(&huge, MAX_DEV, 16);
        assert_eq!(parts.len(), 16);
        assert!(parts.iter().all(|p| p.len() <= MAX_DEV));
        assert!(parts[15].ends_with("[cut: the rest did not fit]"));
        assert_eq!(chunk("", MAX_DEV, 16), vec![String::new()], "an empty text is one empty part");
    }

    #[test]
    fn the_outbox_paces_parts_and_caps_its_queue() {
        let t = Instant::now();
        let mut o = Outbox::default();
        assert!(o.push(1, DevKind::Diag, 7, &"y".repeat(MAX_DEV * 3)));
        assert_eq!(o.len(), 3);
        let first = o.due(t).unwrap();
        assert_eq!((first.part, first.parts, first.id, first.to), (0, 3, 7, 1));
        assert!(o.due(t + Duration::from_millis(100)).is_none(), "5 a second at most");
        assert_eq!(o.due(t + SEND_EVERY).unwrap().part, 1);
        // the cap: a text that does not fit is dropped whole and counted
        for _ in 0..QUEUE_MAX {
            o.push(0xff, DevKind::Note, 0, "n");
        }
        assert!(!o.push(0xff, DevKind::Note, 0, "one too many"));
        assert!(o.len() <= QUEUE_MAX);
        assert!(o.dropped >= 1);
        o.clear();
        assert!(o.is_empty() && o.due(t + SEND_EVERY * 10).is_none());
    }

    #[test]
    fn log_entries_have_the_time_sender_build_and_text_on_one_line() {
        let t = UNIX_EPOCH + Duration::from_secs(1_797_108_000);
        let stamp = utc_stamp(t);
        assert_eq!(stamp, "2026-12-12T20:40:00Z");
        assert_eq!(utc_stamp(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(utc_stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29T00:00:00Z");
        let b = build_line("0.2.4", 6, Some("45b3ecd2d15d2468a1d7"));
        assert_eq!(b, "Altify MP 0.2.4 protocol 6 dll 45b3ecd2d15d");
        assert_eq!(build_line("0.2.4", 6, None), "Altify MP 0.2.4 protocol 6 dll unknown");
        let e = log_entry(&stamp, "Ann\x1b", 2, Some(&b), DevKind::Note, (0, 1), "puppet\nlags");
        assert_eq!(e, "2026-12-12T20:40:00Z Ann #2 [Altify MP 0.2.4 protocol 6 dll 45b3ecd2d15d] note: puppet / lags");
        assert!(!e.contains('\n'));
        let d = log_entry(&stamp, "Bob", 0, None, DevKind::Diag, (1, 3), "a\nb\x07");
        assert_eq!(d, "2026-12-12T20:40:00Z Bob #0 [build unknown] diag part 2/3\n    | a\n    | b");
    }

    #[test]
    fn entries_are_appended_beside_the_plugin_and_rotated() {
        let dir = std::env::temp_dir().join(format!("altify-devlink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        append(&dir, "one").unwrap();
        append(&dir, "two").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(LOG_FILE)).unwrap().lines().collect::<Vec<_>>(), ["one", "two"]);
        std::fs::write(dir.join(LOG_FILE), vec![b'x'; LOG_MAX as usize + 1]).unwrap();
        append(&dir, "three").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(LOG_FILE)).unwrap(), "three\n");
        assert!(dir.join("altify_mp-devlink.log.old").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
