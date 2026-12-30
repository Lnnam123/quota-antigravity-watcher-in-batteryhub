//! Native BatteryHub-style hover card and vector Antigravity icon renderer.
use crate::draw::{Mask, line_mask, make_font};
use crate::lang::{tr, trf};
use crate::quota::{self, Snapshot};
use std::cell::RefCell;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetTextMetricsW, HFONT, HGDIOBJ, SelectObject,
    TEXTMETRICW,
};

const MIN_W: f32 = 324.0;
const MAX_W: f32 = 368.0;
const PAD_X: f32 = 16.0;
const PAD_TOP: f32 = 15.0;
const PAD_BOTTOM: f32 = 14.0;
const ICON_SLOT: f32 = 17.0;
const ICON_GAP: f32 = 8.0;
const BIG_BOX: f32 = 31.0;
const META_LINE: f32 = 16.0;
const SMALL_LINE: f32 = 15.0;
const BAR_H: f32 = 6.0;

/// BatteryHub theme colours (`colours` field in `draw` command: 0xBBGGRR).
pub struct Look {
    text: COLORREF,
    dim: COLORREF,
    stroke: COLORREF,
    accent: COLORREF,
    red: COLORREF,
    track: COLORREF,
    light: bool,
    s: f32,
}

impl Look {
    pub fn new(colors: &[u32], light: bool, s: f32) -> Option<Self> {
        let &[_panel, text, dim, stroke, accent, _blue, red, track, ..] = colors else {
            return None;
        };
        let [text, dim, stroke, accent, red, track] =
            [text, dim, stroke, accent, red, track].map(COLORREF);
        Some(Self { text, dim, stroke, accent, red, track, light, s })
    }

    pub fn fallback(light: bool, s: f32) -> Self {
        let colors: [u32; 8] = if light {
            [0xfafafa, 0x1a1a1a, 0x606060, 0xd0d0d0, 0xb86a00, 0xc06000, 0x2020c0, 0xdddddd]
        } else {
            [0x1c1c1c, 0xf0f0f0, 0x9a9a9a, 0x3a3a3a, 0x40c8ff, 0xff9040, 0x4040f0, 0x303030]
        };
        Self::new(&colors, light, s).unwrap()
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }

    /// Accent when healthy, amber when approaching `low_at`, red when at or below `low_at`.
    fn quota_color(&self, pct: u32, low_at: u32) -> COLORREF {
        if pct <= low_at {
            self.red
        } else if pct <= (low_at * 2).min(50) {
            if self.light { COLORREF(0x00_70B2) } else { COLORREF(0x40_B0F0) }
        } else {
            self.accent
        }
    }
}

#[derive(Clone, Copy)]
struct Font {
    font: HFONT,
    ascent: i32,
}

#[derive(Clone, Copy)]
struct Fonts {
    scale: f32,
    name: Font,
    big: Font,
    group: Font,
    meta: Font,
    small: Font,
}

thread_local! {
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
}

fn fonts(s: f32) -> Fonts {
    FONTS.with_borrow_mut(|kept| {
        if let Some(f) = kept.filter(|f| f.scale == s) {
            return f;
        }
        if let Some(old) = kept.take() {
            crate::draw::forget_masks();
            for f in [old.name, old.big, old.group, old.meta, old.small] {
                let _ = unsafe { DeleteObject(HGDIOBJ(f.font.0)) };
            }
        }
        let mk = |px: f32, weight: i32, face: &str| {
            let font = make_font((px * s).round().max(8.0) as i32, weight, face, "Segoe UI");
            Font { font, ascent: ascent(font) }
        };
        let (text, display) = ("Segoe UI Variable Text", "Segoe UI Variable Display");
        *kept.insert(Fonts {
            scale: s,
            name: mk(13.5, 600, text),
            big: mk(31.0, 600, display),
            group: mk(12.5, 600, text),
            meta: mk(12.5, 400, text),
            small: mk(11.5, 400, text),
        })
    })
}

fn ascent(font: HFONT) -> i32 {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut tm);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        tm.tmAscent
    }
}

fn fit(text: &str, font: Font, light: bool, room: i32) -> Mask {
    let full = line_mask(text, font.font, light);
    if full.w <= room || room <= 0 {
        return full;
    }
    let cut = |end: usize| line_mask(&format!("{}\u{2026}", text[..end].trim_end()), font.font, light);
    text.char_indices()
        .rev()
        .map(|(end, _)| cut(end))
        .find(|m| m.w <= room)
        .unwrap_or_else(|| cut(0))
}

/// Premultiplied `0xAARRGGBB` bitmap for a rendered hover card.
pub struct Card {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    /// Interactive click zones `[left, top, right, bottom]` in picture pixels.
    pub areas: Vec<[i32; 4]>,
}

impl Card {
    fn blend(&mut self, x: i32, y: i32, c: COLORREF, a: u32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a == 0 {
            return;
        }
        let d = &mut self.px[(y * self.w + x) as usize];
        let part = |from: u32, to: u32| (from * a + (*d >> to & 0xFF) * (255 - a)) / 255;
        *d = part(255, 24) << 24
            | part(c.0 & 0xFF, 16) << 16
            | part(c.0 >> 8 & 0xFF, 8) << 8
            | part(c.0 >> 16 & 0xFF, 0);
    }

    fn mask(&mut self, m: &Mask, x: i32, y: i32, c: COLORREF) {
        for (i, &a) in m.a.iter().enumerate() {
            self.blend(x + i as i32 % m.w, y + i as i32 / m.w, c, a.into());
        }
    }

    fn text(&mut self, m: &Mask, x: i32, top: i32, lh: i32, c: COLORREF) {
        self.mask(m, x, top + (lh - m.h) / 2, c);
    }

    /// Horizontal pill bar with anti-aliased semicircular caps.
    fn hbar(&mut self, x: i32, y: i32, w: i32, h: i32, c: COLORREF) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = h as f32 / 2.0;
        for dy in 0..h {
            let cy = dy as f32 + 0.5 - r;
            for dx in 0..w {
                let cx = dx as f32 + 0.5;
                let off = (r - cx).max(cx - (w as f32 - r)).max(0.0);
                let a = if off > 0.0 {
                    (r + 0.5 - off.hypot(cy)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.blend(x + dx, y + dy, c, (a * 255.0).round() as u32);
            }
        }
    }
}

/// Anti-aliased 4-point Antigravity sparkle icon (`n x n` alpha mask).
pub fn icon(n: i32) -> Mask {
    const SUB: i32 = 4;
    let ink = |x: f32, y: f32| {
        let dx = (x - 0.5).abs();
        let dy = (y - 0.5).abs();
        let star = dx.powf(0.62) + dy.powf(0.62) <= 0.44_f32.powf(0.62);
        let inner = dx.hypot(dy) < 0.08;
        star && !inner
    };
    let at = |p: i32, s: i32| (p as f32 + (s as f32 + 0.5) / SUB as f32) / n as f32;
    let cover = |i: i32| {
        (0..SUB * SUB)
            .filter(|s| ink(at(i % n, s % SUB), at(i / n, s / SUB)))
            .count() as i32
    };
    Mask {
        w: n,
        h: n,
        a: (0..n * n)
            .map(|i| (cover(i) * 255 / (SUB * SUB)) as u8)
            .collect(),
    }
}

/// Renders the hover card for `snapshot`.
pub fn card(name: &str, snap: &Snapshot, low_at: u32, t: &Look) -> Card {
    let (f, light) = (fonts(t.s), t.light);
    let px = |v: f32| t.px(v);
    let line = |text: &str, font: Font| line_mask(text, font.font, light);

    let lowest = snap.lowest_pct();
    let (status_text, status_bad) = if snap.loading && snap.groups.is_empty() {
        (tr("Updating..."), false)
    } else if snap.error.is_some() && snap.groups.is_empty() {
        (tr("Error"), true)
    } else if let Some(p) = lowest {
        if p <= low_at { (tr("Low"), true) } else { (tr("OK"), false) }
    } else {
        (tr("No quota data"), false)
    };
    let status = line(&status_text, f.small);

    let pad = px(PAD_X);
    let name_x = pad + px(ICON_SLOT) + px(ICON_GAP);
    let w = (name_x + line(name, f.name).w + px(12.0) + status.w + pad)
        .clamp(px(MIN_W), px(MAX_W));
    let right = w - pad;
    let title = fit(name, f.name, light, right - status.w - px(10.0) - name_x);

    let figures_y = px(PAD_TOP) + title.h + px(10.0);
    let figures_h = px(META_LINE) + px(2.0) + px(SMALL_LINE);
    let top_rule = figures_y + figures_h + px(10.0);
    let body_start = top_rule + px(10.0);

    let bucket_step = px(META_LINE) + px(4.0) + px(BAR_H) + px(9.0);
    let group_header_h = px(META_LINE) + px(6.0);
    let group_gap = px(6.0);

    let body_h = if snap.groups.is_empty() {
        px(META_LINE) + px(6.0)
    } else {
        let mut h = 0;
        for (idx, g) in snap.groups.iter().enumerate() {
            if idx > 0 {
                h += group_gap;
            }
            h += group_header_h + bucket_step * g.buckets.len() as i32;
        }
        h - px(4.0)
    };

    let foot_rule = body_start + body_h + px(6.0);
    let foot_y = foot_rule + px(9.0);
    let h = foot_y + px(SMALL_LINE) + px(PAD_BOTTOM);

    let mut cv = Card {
        w,
        h,
        px: vec![0u32; (w * h) as usize],
        areas: Vec::new(),
    };

    let base = px(PAD_TOP) + f.name.ascent;
    let icon_sz = px(16.0).max(8);
    cv.mask(
        &icon(icon_sz),
        pad + (px(ICON_SLOT) - icon_sz) / 2,
        base - px(13.5 * 0.7 / 2.0) - icon_sz / 2,
        t.accent,
    );
    cv.mask(&title, name_x, base - f.name.ascent, t.text);
    cv.mask(
        &status,
        right - status.w,
        base - f.small.ascent,
        if status_bad { t.red } else { t.dim },
    );

    let big_text = match lowest {
        Some(p) => format!("{p}%"),
        None if snap.loading => "\u{2026}".into(),
        None => "\u{2014}".into(),
    };
    let big_color = match lowest {
        Some(p) if p <= low_at => t.red,
        None if snap.error.is_some() => t.red,
        _ => t.text,
    };
    cv.text(
        &line(&big_text, f.big),
        pad,
        figures_y + figures_h - px(BIG_BOX),
        px(BIG_BOX),
        big_color,
    );

    if let Some((grp_name, bucket)) = snap
        .groups
        .iter()
        .flat_map(|g| g.buckets.iter().map(move |b| (&g.name, b)))
        .min_by_key(|(_, b)| b.remaining_pct)
    {
        let top_right = format!("{grp_name} \u{00b7} {}", quota::window_label(bucket));
        let top_m = fit(&top_right, f.meta, light, right - pad - px(96.0));
        let bot_m = fit(&quota::reset_text(bucket), f.small, light, right - pad - px(96.0));
        cv.text(&top_m, right - top_m.w, figures_y, px(META_LINE), t.text);
        cv.text(
            &bot_m,
            right - bot_m.w,
            figures_y + figures_h - px(SMALL_LINE),
            px(SMALL_LINE),
            t.dim,
        );
    }

    for x in pad..right {
        cv.blend(x, top_rule, t.stroke, 128);
    }

    let bar_w = (right - pad).max(1);
    let bar_h = px(BAR_H).max(4);
    if snap.groups.is_empty() {
        let msg = if snap.loading {
            tr("Loading quota...")
        } else if let Some(err) = &snap.error {
            err.clone()
        } else {
            tr("No quota data")
        };
        let m = fit(&msg, f.meta, light, bar_w);
        cv.text(&m, pad, body_start, px(META_LINE), if snap.error.is_some() { t.red } else { t.dim });
    } else {
        let mut y = body_start;
        for (idx, group) in snap.groups.iter().enumerate() {
            if idx > 0 {
                y += group_gap;
            }
            let gm = fit(&group.name, f.group, light, bar_w);
            cv.text(&gm, pad, y, px(META_LINE), t.text);
            y += group_header_h;

            for bucket in &group.buckets {
                let pct_str = format!("{}%", bucket.remaining_pct);
                let pct_m = line(&pct_str, f.meta);
                let pct_col = if bucket.remaining_pct <= low_at { t.red } else { t.text };
                cv.text(&pct_m, right - pct_m.w, y, px(META_LINE), pct_col);

                let reset_m = line(&quota::reset_text(bucket), f.small);
                let reset_x = right - pct_m.w - px(10.0) - reset_m.w;
                cv.text(&reset_m, reset_x, y, px(META_LINE), t.dim);

                let lbl_room = (reset_x - px(8.0) - pad).max(20);
                let lbl_m = fit(&quota::window_label(bucket), f.meta, light, lbl_room);
                cv.text(&lbl_m, pad, y, px(META_LINE), t.dim);

                let bar_y = y + px(META_LINE) + px(4.0);
                cv.hbar(pad, bar_y, bar_w, bar_h, t.track);
                let filled_w = ((bar_w as f64) * bucket.remaining_fraction).round() as i32;
                if filled_w > 0 {
                    cv.hbar(
                        pad,
                        bar_y,
                        filled_w.clamp(bar_h, bar_w),
                        bar_h,
                        t.quota_color(bucket.remaining_pct, low_at),
                    );
                }
                y += bucket_step;
            }
        }
    }

    for x in pad..right {
        cv.blend(x, foot_rule, t.stroke, 128);
    }

    let updated = if snap.loading && snap.fetched_at.is_none() {
        tr("Updating...")
    } else if let Some(at) = snap.fetched_at {
        let secs = at.elapsed().as_secs();
        let ago = if secs < 3 {
            tr("just now")
        } else if secs < 60 {
            trf("{n}s ago", &[("n", &secs.to_string())])
        } else {
            trf("{n}m ago", &[("n", &(secs / 60).to_string())])
        };
        let base = trf("Updated {t}", &[("t", &ago)]);
        if snap.loading { format!("{base} \u{00b7} \u{2026}") } else { base }
    } else {
        tr("No quota data")
    };
    let refresh_lbl = line(&tr("Click to refresh"), f.small);
    let updated_m = fit(&updated, f.small, light, right - pad - refresh_lbl.w - px(10.0));
    cv.text(&updated_m, pad, foot_y, px(SMALL_LINE), t.dim);
    cv.text(&refresh_lbl, right - refresh_lbl.w, foot_y, px(SMALL_LINE), t.accent);

    cv.areas.push([
        (right - refresh_lbl.w - px(6.0)).max(pad),
        (foot_y - px(4.0)).max(0),
        (right + px(4.0)).min(w),
        (foot_y + px(SMALL_LINE) + px(4.0)).min(h),
    ]);

    cv
}
