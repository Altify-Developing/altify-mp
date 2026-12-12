//! What Altify MP draws over the game while in a world, as a host HUD layer (plugin API 1.2): name
//! tags over the remote players, the player list for a while after `/players`, the last chat lines
//! and the chat line being typed. No background: only text with a shadow, so the game and the
//! other plugins stay visible; with nothing to show, nothing is drawn at all. Every pixel the text
//! touched is made opaque (GDI leaves alpha at 0).

use crate::game;
use crate::proto::PlayerState;
use crate::ws_api::*;
use std::time::Duration;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

const CHAT_FADE: Duration = Duration::from_secs(20);

struct Text {
    s: String,
    x: i32,
    y: i32,
    colour: u32,
    centre: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn range_m(a: [f32; 3], b: [f32; 3]) -> Option<u32> {
    let d = (a[0] - b[0]).hypot(a[1] - b[1]);
    d.is_finite().then_some(d.round().clamp(0.0, 99_999.0) as u32)
}

fn player_label(name: &str, own: Option<PlayerState>, remote: Option<PlayerState>) -> String {
    let distance = own.zip(remote).and_then(|(a, b)| range_m(a.pos, b.pos));
    let state = match remote {
        Some(p) if p.health == 0 => " [DOWN]",
        Some(p) if p.vehicle != 0 || p.ride != 0 => " [IN VEHICLE]",
        _ => "",
    };
    match distance {
        Some(d) => format!("{name} [{d} m]{state}"),
        None => format!("{name}{state}"),
    }
}

fn player_colour(slot: u8) -> u32 {
    const COLOURS: [u32; 8] = [0x71d8ff, 0xffd166, 0x8ee081, 0xff8a80, 0xb9a2ff, 0x5de2c5, 0xffaa64, 0xf28ccb];
    COLOURS[usize::from(slot) % COLOURS.len()]
}

/// The texts for a frame of `w` x `h`; empty when not in a world.
fn layout(w: i32, h: i32, line: i32) -> Vec<Text> {
    game::with(|s| {
        let mut out = Vec::new();
        let Some(_) = s.role else { return out };
        // the player list's box (top right), while it shows: no name tag is drawn over it
        let list = s.list_until.is_some_and(|t| std::time::Instant::now() < t);
        let (px, py0) = (w - 300, h / 6);
        let list_box = (px - 40, py0 - line, w, py0 + line * (s.players.len() as i32 + 3));
        for (&slot, r) in &s.players {
            if let Some((x, y)) = r.screen
                && (0.0..=1.0).contains(&x)
                && (0.0..=1.0).contains(&y)
            {
                let (tx, ty) = ((x * w as f32) as i32, (y * h as f32) as i32 - line / 2);
                if list && tx >= list_box.0 && tx <= list_box.2 && ty >= list_box.1 && ty <= list_box.3 {
                    continue;
                }
                // players standing close: their tags stack instead of covering each other
                let label = player_label(&r.name, s.own, r.last);
                let ty = stack(&out, tx, ty, &label, line);
                out.push(Text { s: label, x: tx, y: ty, colour: player_colour(slot), centre: true });
            }
        }
        // the player list, on demand (top right)
        if list {
            let mut py = py0;
            out.push(Text { s: format!("Altify MP: {} ({} players)", s.status, s.players.len() + 1), x: px, y: py, colour: 0x7fd4ff, centre: false });
            py += line;
            out.push(Text { s: format!("{} (you)", s.my_name), x: px, y: py, colour: 0xc8ffc8, centre: false });
            for (slot, r) in &s.players {
                py += line;
                let path = s.paths.get(slot).map_or("", String::as_str);
                out.push(Text { s: format!("{}  {path}", r.name), x: px, y: py, colour: player_colour(*slot), centre: false });
            }
        }
        // chat, left, above the middle: clear of the host's chat box in the bottom left corner
        let (cx, mut cy) = (20, h * 2 / 5);
        for (name, text, at) in &s.chat {
            if at.elapsed() < CHAT_FADE {
                out.push(Text { s: format!("{name}: {text}"), x: cx, y: cy, colour: 0xffffff, centre: false });
                cy += line;
            }
        }
        if let Some(t) = &s.typing {
            out.push(Text { s: format!("say> {t}_"), x: cx, y: cy + line / 2, colour: 0xffe080, centre: false });
        }
        out
    })
}

/// The height for a centred tag at (x, y) that clears the tags placed so far: moved up a line at a
/// time while it would overlap one (about the text's width apart sideways, a line apart up and down).
fn stack(placed: &[Text], x: i32, mut y: i32, name: &str, line: i32) -> i32 {
    let half = |s: &str| (s.chars().count() as i32 * line) / 3;
    for _ in 0..placed.len() {
        let hit = placed.iter().filter(|t| t.centre).any(|t| (t.x - x).abs() < half(&t.s) + half(name) && (t.y - y).abs() < line);
        if !hit {
            break;
        }
        y -= line;
    }
    y
}

/// Draws into the host's frame. False when there is nothing to show.
pub fn draw(f: &mut Frame) -> bool {
    let (w, h) = (f.width, f.height);
    if w <= 0 || h <= 0 || f.bits.is_null() || f.hdc.is_null() {
        return false;
    }
    *LAST_SIZE.lock().unwrap_or_else(|p| p.into_inner()) = (w, h);
    let size = (h / 54).clamp(13, 24);
    let texts = layout(w, h, size + 4);
    if texts.is_empty() {
        return false;
    }
    let face = wide(&host().map_or_else(|| "Segoe UI".to_string(), |h| h.font()));
    let n = (w * h) as usize;
    unsafe {
        let dc = f.hdc as HDC;
        let font = CreateFontW(-size, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        for t in &texts {
            let s = wide(&t.s);
            let width = (t.s.chars().count() as i32 + 2) * size;
            let x = if t.centre { t.x - width / 2 } else { t.x };
            let fl = DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | if t.centre { DT_CENTER } else { DT_LEFT };
            // a dark shadow, then the text
            for (dx, c) in [(2, 0x101010u32), (0, t.colour)] {
                SetTextColor(dc, (c & 0xff) << 16 | (c & 0xff00) | (c >> 16 & 0xff));
                let mut r = RECT { left: x + dx, top: t.y + dx, right: x + width + dx, bottom: t.y + size + 8 + dx };
                DrawTextW(dc, s.as_ptr(), (s.len() - 1) as i32, &mut r, fl);
            }
        }
        SelectObject(dc, old);
        DeleteObject(font);
        GdiFlush();
        let px = std::slice::from_raw_parts_mut(f.bits, n);
        for p in px.iter_mut() {
            if *p & 0x00ff_ffff != 0 {
                *p |= 0xff00_0000;
            }
        }
    }
    true
}

/// `/mpshot <file.bmp> [w h]`: draws the HUD into a 32-bit BMP (premultiplied BGRA, alpha kept)
/// for a screenshot script to lay over a capture of the game window. The size defaults to the
/// last one the host asked for (the host draws only while the game has the focus).
pub fn save_bmp(path: &str, size: Option<(i32, i32)>) -> Result<String, String> {
    let (w, h) = size.unwrap_or_else(|| *LAST_SIZE.lock().unwrap_or_else(|p| p.into_inner()));
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err("give the size: mpshot <file.bmp> <width> <height>".into());
    }
    let mut px = vec![0u32; (w * h) as usize];
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            std::ptr::write_bytes(bits as *mut u32, 0, px.len());
            let mut f = Frame { hdc: dc, bits: bits as *mut u32, width: w, height: h, client_w: w, client_h: h };
            draw(&mut f);
            GdiFlush();
            let n = px.len();
            px.copy_from_slice(std::slice::from_raw_parts(bits as *const u32, n));
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    let mut out = Vec::with_capacity(54 + px.len() * 4);
    let size = 54 + px.len() as u32 * 4;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&(-h).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    px.iter().for_each(|p| out.extend_from_slice(&p.to_le_bytes()));
    std::fs::write(path, out).map_err(|e| format!("{path}: {e}"))?;
    Ok(format!("HUD {w}x{h} saved to {path}"))
}

/// The client size the host last asked the HUD for.
static LAST_SIZE: std::sync::Mutex<(i32, i32)> = std::sync::Mutex::new((0, 0));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_labels_show_range_and_vehicle_or_down_state() {
        let own = PlayerState { pos: [0.0, 0.0, 0.0], health: 100, ..Default::default() };
        let car = PlayerState { pos: [3.0, 4.0, 0.0], health: 100, vehicle: 1, ..Default::default() };
        let down = PlayerState { pos: [3.0, 4.0, 0.0], health: 0, ..Default::default() };
        assert_eq!(player_label("Ada", Some(own), Some(car)), "Ada [5 m] [IN VEHICLE]");
        assert_eq!(player_label("Ada", Some(own), Some(down)), "Ada [5 m] [DOWN]");
        assert_eq!(player_label("Ada", None, None), "Ada");
        let bad = PlayerState { pos: [f32::NAN, 4.0, 0.0], health: 100, ..Default::default() };
        assert_eq!(player_label("Ada", Some(own), Some(bad)), "Ada");
    }

    #[test]
    fn close_tags_stack() {
        let t = |s: &str, x, y| Text { s: s.into(), x, y, colour: 0, centre: true };
        let mut placed = vec![t("Ann", 500, 300)];
        let y = stack(&placed, 505, 302, "Bob", 20);
        assert_eq!(y, 282, "one line up");
        placed.push(t("Bob", 505, y));
        assert_eq!(stack(&placed, 498, 300, "Cy", 20), 260, "two lines up");
        assert_eq!(stack(&placed, 900, 300, "Far", 20), 300, "far apart: unchanged");
    }
}
