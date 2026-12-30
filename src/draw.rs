//! Windows GDI ClearType text mask rendering and BatteryHub shared-memory pixel transfer.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, COLORREF, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Memory::{FILE_MAP_WRITE, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile};
use windows::core::HSTRING;

/// Maximum pixels BatteryHub accepts per frame (4 MB / 4 bytes per pixel).
pub const MAX_PIXELS: usize = 1_048_576;

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

/// Ink coverage of a rendered text string.
#[derive(Clone)]
pub struct Mask {
    pub w: i32,
    pub h: i32,
    pub a: Vec<u8>,
}

thread_local! {
    static MASKS: RefCell<(HashMap<(isize, bool, String), Mask>, usize)> = RefCell::default();
}

pub fn forget_masks() {
    MASKS.with_borrow_mut(|m| *m = Default::default());
}

const MASK_CACHE_BYTES: usize = 64 * 1024;

fn cached_mask(key: (isize, bool, String), draw: impl FnOnce() -> Mask) -> Mask {
    if let Some(m) = MASKS.with(|c| c.borrow().0.get(&key).cloned()) {
        return m;
    }
    let m = draw();
    if !m.a.is_empty() && m.a.len() <= MASK_CACHE_BYTES / 16 {
        MASKS.with(|c| {
            let c = &mut *c.borrow_mut();
            if c.1 + m.a.len() > MASK_CACHE_BYTES {
                *c = Default::default();
            }
            c.1 += m.a.len();
            c.0.insert(key, m.clone());
        });
    }
    m
}

/// Renders `text` into a line-height coverage mask so texts of the same font share a baseline.
pub fn line_mask(text: &str, font: HFONT, dark_on_light: bool) -> Mask {
    cached_mask((font.0 as isize, dark_on_light, format!("\u{1}{text}")), || {
        draw_mask(text, font, dark_on_light, true)
    })
}

fn draw_mask(text: &str, font: HFONT, dark_on_light: bool, whole_line: bool) -> Mask {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old_f = SelectObject(dc, HGDIOBJ(font.0));
        let wtext: Vec<u16> = text.encode_utf16().collect();
        let mut sz = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &wtext, &mut sz);
        let (w, h) = (sz.cx + 8, sz.cy + 8);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let mut out = Mask { w: 0, h: 0, a: Vec::new() };
        if let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old_b = SelectObject(dc, HGDIOBJ(bmp.0));
            let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
            px.fill(if dark_on_light { 0xFFFF_FFFF } else { 0 });
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, if dark_on_light { rgb(0, 0, 0) } else { rgb(255, 255, 255) });
            let _ = TextOutW(dc, 4, 4, &wtext);
            let _ = GdiFlush();
            let cover = |v: u32| -> u8 {
                let c = ((v & 0xFF) + ((v >> 8) & 0xFF) + ((v >> 16) & 0xFF)) / 3;
                (if dark_on_light { 255 - c } else { c }) as u8
            };
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
            for y in 0..h {
                for x in 0..w {
                    if cover(px[(y * w + x) as usize]) != 0 {
                        x0 = x0.min(x);
                        x1 = x1.max(x);
                        y0 = y0.min(y);
                        y1 = y1.max(y);
                    }
                }
            }
            if whole_line {
                (y0, y1) = (4, (4 + sz.cy - 1).max(y1));
                if x1 < 0 {
                    out.h = sz.cy;
                }
            }
            if x1 >= 0 {
                out.w = x1 - x0 + 1;
                out.h = y1 - y0 + 1;
                out.a = Vec::with_capacity((out.w * out.h) as usize);
                for y in 0..out.h {
                    for x in 0..out.w {
                        out.a.push(cover(px[((y0 + y) * w + x0 + x) as usize]));
                    }
                }
            }
            SelectObject(dc, old_b);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        SelectObject(dc, old_f);
        let _ = DeleteDC(dc);
        out
    }
}

/// Creates a ClearType font, falling back when the preferred face is unavailable.
pub fn make_font(px: i32, weight: i32, face: &str, fallback: &str) -> HFONT {
    let face = if px <= 16 && face.starts_with("Segoe UI Variable") {
        "Segoe UI"
    } else {
        face
    };
    for f in [face, fallback] {
        unsafe {
            let h = CreateFontW(
                -px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                &HSTRING::from(f),
            );
            if f == fallback {
                return h;
            }
            let dc = CreateCompatibleDC(None);
            let o = SelectObject(dc, HGDIOBJ(h.0));
            let mut got = [0u16; 64];
            GetTextFaceW(dc, Some(&mut got));
            SelectObject(dc, o);
            let _ = DeleteDC(dc);
            let actual = String::from_utf16_lossy(
                &got[..got.iter().position(|&c| c == 0).unwrap_or(got.len())],
            );
            if actual.eq_ignore_ascii_case(f) {
                return h;
            }
            let _ = DeleteObject(HGDIOBJ(h.0));
        }
    }
    unreachable!()
}

/// Copies premultiplied `0xAARRGGBB` (`[B, G, R, A]` on little-endian Windows) pixels into
/// BatteryHub's named shared memory buffer.
pub fn write_shared_memory(name: &str, px: &[u32]) -> bool {
    if px.is_empty() || px.len() > MAX_PIXELS {
        return false;
    }
    let byte_len = px.len() * 4;
    unsafe {
        let Ok(handle) = OpenFileMappingW(FILE_MAP_WRITE.0, false, &HSTRING::from(name)) else {
            return false;
        };
        let view = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, byte_len);
        if view.Value.is_null() {
            let _ = CloseHandle(handle);
            return false;
        }
        std::ptr::copy_nonoverlapping(px.as_ptr() as *const u8, view.Value as *mut u8, byte_len);
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(handle);
        true
    }
}
