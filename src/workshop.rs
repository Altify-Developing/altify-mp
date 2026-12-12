//! Mods from the Altify official GitHub for a player joining a party.
//!
//! The first `/join <pass>` reads the list of official mods (`mods.txt` in
//! Altify-Developing/altify-mods) and compares it with the plugins folder. If plugins are missing
//! or differ, it names each one with the repository it comes from and asks for the same `/join`
//! again. The second `/join <pass>` downloads them, checks each SHA-256 against the list, puts them
//! in the plugins folder and joins. Only addresses under github.com/Altify-Developing are used.
//! Without an answer from GitHub the join goes on as before.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const LIST_URL: &str = "https://raw.githubusercontent.com/Altify-Developing/altify-mods/main/mods.txt";
const TRUSTED: &str = "https://github.com/Altify-Developing/";
/// How long a list waits for the second `/join`.
const CONFIRM_FOR: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub struct Mod {
    pub file: String,
    pub version: String,
    pub sha256: String,
    pub url: String,
    pub repo: String,
}

/// The mods waiting for the second `/join`: the pass they were listed for and when.
struct Pending {
    pass: String,
    addr: Option<std::net::SocketAddr>,
    mods: Vec<Mod>,
    at: Instant,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static BUSY: Mutex<bool> = Mutex::new(false);

/// Parses `mods.txt`: one plugin per line, `file  version  sha256  url  repo` split by tabs.
/// Lines starting with `#`, other kinds and anything outside the Altify GitHub are left out.
pub fn parse(text: &str) -> Vec<Mod> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').map(str::trim).collect();
            let [file, kind, version, sha, url, repo] = f.as_slice() else { return None };
            let safe_name = file.ends_with(".dll")
                && file.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
                && !file.contains("..");
            let ok = *kind == "plugin"
                && safe_name
                && sha.len() == 64
                && sha.chars().all(|c| c.is_ascii_hexdigit())
                && url.starts_with(TRUSTED)
                && repo.starts_with(TRUSTED);
            ok.then(|| Mod { file: file.to_string(), version: version.to_string(), sha256: sha.to_ascii_lowercase(), url: url.to_string(), repo: repo.to_string() })
        })
        .collect()
}

/// The official mods this plugins folder lacks or has in another build.
pub fn missing(list: &[Mod], dir: &Path) -> Vec<Mod> {
    list.iter().filter(|m| sha256_file(&dir.join(&m.file)).as_deref() != Some(m.sha256.as_str())).cloned().collect()
}

pub fn sha256_file(p: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let b = std::fs::read(p).ok()?;
    Some(Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect())
}

/// The text that asks for the second `/join`.
pub fn ask_text(mods: &[Mod], pass: &str) -> String {
    let mut s = format!("this party uses {} mod(s) you do not have, from the Altify official GitHub:\n", mods.len());
    for m in mods {
        s += &format!("  {} {}  from {}\n", m.file, m.version, m.repo);
    }
    s += &format!("type /join {pass} again to download them all (SHA-256 checked), or wait 5 minutes to cancel");
    s
}

/// The folder this DLL was loaded from (the trainer's plugins folder).
pub fn plugins_dir() -> Option<PathBuf> {
    module_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// The file this DLL was loaded from: the bytes that are running (a trainer that loads plugins
/// from a copy loads that copy, so the plugins folder's `altify_mp.dll` may be another build).
pub fn module_path() -> Option<PathBuf> {
    use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
    let mut m = std::ptr::null_mut();
    let here = module_path as *const () as *const u16;
    if unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, here, &mut m) } == 0 {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// Downloads with the curl that ships with Windows, no window, HTTPS only.
fn fetch(url: &str, out: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let curl = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("curl.exe")).unwrap_or_else(|| "curl.exe".into());
    let st = std::process::Command::new(curl)
        .args(["-fsSL", "--proto", "=https", "--max-time", "120", "-o"])
        .arg(out)
        .arg(url)
        .creation_flags(0x0800_0000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("download failed ({url})")) }
}

fn fetch_text(url: &str, dir: &Path) -> Result<String, String> {
    let tmp = dir.join("altify-mods.txt.download");
    let r = fetch(url, &tmp).and_then(|_| std::fs::read_to_string(&tmp).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&tmp);
    r
}

/// Puts one mod in the folder: download beside it, check the hash, move the old file aside (a
/// loaded DLL can be renamed but not overwritten) and the new one in.
fn install(m: &Mod, dir: &Path) -> Result<(), String> {
    let tmp = dir.join(format!("{}.download", m.file));
    fetch(&m.url, &tmp)?;
    if sha256_file(&tmp).as_deref() != Some(m.sha256.as_str()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: hash does not match the official list, not installed", m.file));
    }
    let dst = dir.join(&m.file);
    if dst.exists() {
        let old = dir.join(format!("{}.old", m.file));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&dst, &old).map_err(|e| format!("{}: {e}", m.file))?;
    }
    std::fs::rename(&tmp, &dst).map_err(|e| format!("{}: {e}", m.file))
}

/// What `/join` does now: `None` joins at once; `Some(reply)` means the check runs or a download
/// was asked for, and the join follows by itself (through `join`).
pub fn on_join(pass: &str, addr: Option<std::net::SocketAddr>, say: fn(&str), join: fn(String, Option<std::net::SocketAddr>)) -> Option<String> {
    let mut busy = BUSY.lock().unwrap_or_else(|p| p.into_inner());
    if *busy {
        return Some("still busy with the mod check, wait a moment".into());
    }
    let confirmed = {
        let mut p = PENDING.lock().unwrap_or_else(|p| p.into_inner());
        match p.take() {
            Some(q) if q.pass == pass && q.at.elapsed() < CONFIRM_FOR => Some(q),
            _ => None,
        }
    };
    let dir = plugins_dir()?;
    *busy = true;
    let pass = pass.to_string();
    match confirmed {
        Some(q) => {
            let n = q.mods.len();
            std::thread::spawn(move || {
                let mut done = Vec::new();
                for m in &q.mods {
                    match install(m, &dir) {
                        Ok(()) => done.push(m.file.clone()),
                        Err(e) => say(&e),
                    }
                }
                let mp_changed = done.iter().any(|f| f.eq_ignore_ascii_case("altify_mp.dll"));
                *BUSY.lock().unwrap_or_else(|p| p.into_inner()) = false;
                if done.is_empty() {
                    say("no mod was installed; joining as you are");
                    join(q.pass, q.addr);
                } else if mp_changed {
                    say(&format!("installed {}. Altify MP itself was updated: restart the game, then /join {} again", done.join(", "), q.pass));
                } else {
                    say(&format!("installed {}. They load when you restart the game; joining now", done.join(", ")));
                    join(q.pass, q.addr);
                }
            });
            Some(format!("downloading {n} mod(s) from the Altify official GitHub..."))
        }
        None => {
            std::thread::spawn(move || {
                let r = fetch_text(LIST_URL, &dir).map(|t| missing(&parse(&t), &dir));
                *BUSY.lock().unwrap_or_else(|p| p.into_inner()) = false;
                match r {
                    Ok(m) if !m.is_empty() => {
                        say(&ask_text(&m, &pass));
                        *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some(Pending { pass, addr, mods: m, at: Instant::now() });
                    }
                    Ok(_) => {
                        say("joining...");
                        join(pass, addr);
                    }
                    Err(_) => {
                        say("could not reach the Altify GitHub for the mod check; joining as you are");
                        join(pass, addr);
                    }
                }
            });
            Some("checking your mods against the Altify official GitHub...".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn the_list_keeps_only_official_plugins() {
        let t = format!(
            "# file\tkind\tversion\tsha256\turl\trepo\n\
             altify_map.dll\tplugin\tmap-live\t{H}\thttps://github.com/Altify-Developing/altify-mods/releases/download/x/altify_map.dll\thttps://github.com/Altify-Developing/altify-map\n\
             worldsmith_core.dll\tcore\tx\t{H}\thttps://github.com/Altify-Developing/altify-mods/releases/download/x/worldsmith_core.dll\thttps://github.com/Altify-Developing/wstrainer-expanded\n\
             evil.dll\tplugin\tx\t{H}\thttps://github.com/someone/else/evil.dll\thttps://github.com/Altify-Developing/x\n\
             ..\\up.dll\tplugin\tx\t{H}\thttps://github.com/Altify-Developing/a/up.dll\thttps://github.com/Altify-Developing/a\n\
             short.dll\tplugin\tx\tabc\thttps://github.com/Altify-Developing/a/short.dll\thttps://github.com/Altify-Developing/a\n"
        );
        let l = parse(&t);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].file, "altify_map.dll");
    }

    /// Against the live GitHub list: run with `cargo test --release --lib -- --ignored live_`.
    #[test]
    #[ignore]
    fn live_list_downloads_and_installs_every_plugin() {
        let d = std::env::temp_dir().join(format!("amp-live-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("altify_map.dll"), b"old build").unwrap();
        let list = parse(&fetch_text(LIST_URL, &d).unwrap());
        assert_eq!(list.len(), 3, "three official plugins: {list:?}");
        let miss = missing(&list, &d);
        assert_eq!(miss.len(), 3);
        for m in &miss {
            install(m, &d).unwrap();
        }
        assert!(missing(&list, &d).is_empty());
        assert_eq!(std::fs::read(d.join("altify_map.dll.old")).unwrap(), b"old build");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_plugin_with_the_listed_hash_is_not_missing() {
        let d = std::env::temp_dir().join(format!("amp-ws-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.dll"), b"hello").unwrap();
        let hello = sha256_file(&d.join("a.dll")).unwrap();
        let m = |f: &str, h: &str| Mod { file: f.into(), version: "1".into(), sha256: h.into(), url: String::new(), repo: String::new() };
        let list = vec![m("a.dll", &hello), m("b.dll", H)];
        let miss = missing(&list, &d);
        assert_eq!(miss.len(), 1);
        assert_eq!(miss[0].file, "b.dll");
        assert!(ask_text(&miss, "pass words here").contains("/join pass words here again"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
