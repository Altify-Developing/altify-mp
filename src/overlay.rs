//! What Altify MP draws over the game while in a world: name tags over the remote players, the
//! player list (top right), the chat log and the chat line (bottom left). GDI text on the host's
//! frame; every pixel the text touched is made opaque (GDI leaves alpha at 0).

use crate::game;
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

/// The texts for a frame of `w` x `h`; empty when not in a world.
fn layout(w: i32, h: i32, line: i32) -> Vec<Text> {
    game::with(|s| {
        let mut out = Vec::new();
        let Some(_) = s.role else { return out };
        for r in s.players.values() {
            if let Some((x, y)) = r.screen
                && (0.0..=1.0).contains(&x)
                && (0.0..=1.0).contains(&y)
            {
                out.push(Text { s: r.name.clone(), x: (x * w as f32) as i32, y: (y * h as f32) as i32 - line, colour: 0xffffff, centre: true });
            }
        }
        // player list
        let (px, mut py) = (w - 280, 20);
        out.push(Text { s: format!("Altify MP: {} ({} players)", s.status, s.players.len() + 1), x: px, y: py, colour: 0x7fd4ff, centre: false });
        for r in s.players.values() {
            py += line;
            out.push(Text { s: r.name.clone(), x: px, y: py, colour: 0xffffff, centre: false });
        }
        // chat
        let mut cy = h - 120 - line * (s.chat.len() as i32);
        for (name, text, at) in &s.chat {
            if at.elapsed() < CHAT_FADE {
                out.push(Text { s: format!("{name}: {text}"), x: 20, y: cy, colour: 0xffffff, centre: false });
            }
            cy += line;
        }
        if let Some(t) = &s.typing {
            out.push(Text { s: format!("say> {t}_"), x: 20, y: h - 110, colour: 0xffe080, centre: false });
        }
        out
    })
}

/// Draws into the host's frame. False when there is nothing to show.
pub fn draw(f: &mut Frame) -> bool {
    let (w, h) = (f.width, f.height);
    if w <= 0 || h <= 0 || f.bits.is_null() || f.hdc.is_null() {
        return false;
    }
    let size = (h / 45).clamp(14, 28);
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
