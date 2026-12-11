//! Text for the Label node: the fonts (IBM Plex Sans and Mono built in, and the system's) and
//! a line of text rasterised to coverage at the image's own resolution, so it is as sharp in
//! an export as on screen. Kerned, no shaping (a caption's Latin text).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};

// The app's own fonts (assets/fonts), the interface's too.
static PLEX_SANS: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans-Regular.ttf");
static PLEX_MONO: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");

/// The built-in families, first in the font list.
pub const BUILT_IN: [&str; 2] = ["IBM Plex Sans", "IBM Plex Mono"];

fn system() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// Every font family: the built-in ones, then the system's (sorted, once each). Found once.
pub fn families() -> &'static [String] {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut system: Vec<String> = system()
            .faces()
            .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
            .filter(|name| !BUILT_IN.contains(&name.as_str()))
            .collect();
        system.sort_by_key(|n| n.to_lowercase());
        system.dedup();
        BUILT_IN
            .iter()
            .map(|s| s.to_string())
            .chain(system)
            .collect()
    })
}

/// Family `name`'s regular face (IBM Plex Sans if there is none by that name).
pub fn font(name: &str) -> FontArc {
    static CACHE: OnceLock<Mutex<HashMap<String, FontArc>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(f) = cache.lock().unwrap().get(name) {
        return f.clone();
    }
    let built_in = |bytes: &'static [u8]| FontArc::try_from_slice(bytes).expect("a built-in font");
    let found = match name {
        "IBM Plex Sans" => built_in(PLEX_SANS),
        "IBM Plex Mono" => built_in(PLEX_MONO),
        _ => {
            let db = system();
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(name)],
                ..Default::default()
            };
            db.query(&query)
                .and_then(|id| {
                    db.with_face_data(id, |data, index| {
                        ab_glyph::FontVec::try_from_vec_and_index(data.to_vec(), index).ok()
                    })
                })
                .flatten()
                .map(FontArc::new)
                .unwrap_or_else(|| built_in(PLEX_SANS))
        }
    };
    cache
        .lock()
        .unwrap()
        .insert(name.to_string(), found.clone());
    found
}

/// A line of text's coverage (0..255) over its box, `x`, `y` its top-left in the image.
#[derive(Clone, Debug, PartialEq)]
pub struct Coverage {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub alpha: Arc<Vec<u8>>,
}

/// `text` in `family`, `px` pixels high (its em), placed in `frame` (left, top, right, bottom)
/// so that its own point at `anchor` (fractions across and down: 0 left / top, 1 right / bottom)
/// sits at the frame's, on an image of `image` pixels (clipped to it). `None`: nothing shows.
pub fn rasterise(
    text: &str,
    family: &str,
    px: f32,
    frame: [f32; 4],
    anchor: (f32, f32),
    image: (u32, u32),
) -> Option<Coverage> {
    let text = text.trim();
    if text.is_empty() || px < 1.0 {
        return None;
    }
    let font = font(family);
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let mut glyphs = Vec::new();
    let mut caret = 0.0f32;
    let mut last = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(previous) = last {
            caret += scaled.kern(previous, id);
        }
        glyphs.push((id, caret));
        caret += scaled.h_advance(id);
        last = Some(id);
    }
    let (width, height) = (caret, scaled.ascent() - scaled.descent());
    let left = frame[0] + (frame[2] - frame[0] - width) * anchor.0;
    let top = frame[1] + (frame[3] - frame[1] - height) * anchor.1;
    let baseline = top + scaled.ascent();
    let outlines: Vec<_> = glyphs
        .into_iter()
        .filter_map(|(id, x)| {
            font.outline_glyph(id.with_scale_and_position(scale, point(left + x, baseline)))
        })
        .collect();
    // The box: every glyph's pixels, within the image.
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for o in &outlines {
        let b = o.px_bounds();
        x0 = x0.min(b.min.x);
        y0 = y0.min(b.min.y);
        x1 = x1.max(b.max.x);
        y1 = y1.max(b.max.y);
    }
    let x0 = x0.floor().max(0.0) as i64;
    let y0 = y0.floor().max(0.0) as i64;
    let x1 = (x1.ceil() as i64).min(image.0 as i64);
    let y1 = (y1.ceil() as i64).min(image.1 as i64);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let mut acc = vec![0.0f32; (w * h) as usize];
    for o in &outlines {
        let b = o.px_bounds();
        o.draw(|gx, gy, c| {
            let x = b.min.x as i64 + gx as i64 - x0;
            let y = b.min.y as i64 + gy as i64 - y0;
            if x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                let a = &mut acc[(y as u32 * w + x as u32) as usize];
                *a = (*a + c).min(1.0);
            }
        });
    }
    Some(Coverage {
        x: x0 as u32,
        y: y0 as u32,
        width: w,
        height: h,
        alpha: Arc::new(acc.iter().map(|a| (a * 255.0).round() as u8).collect()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_lands_where_its_anchor_says() {
        let image = (400, 200);
        let frame = [20.0, 20.0, 380.0, 180.0];
        // Bottom right: its box ends by the frame's corner.
        let c = rasterise(
            "Graft 2026",
            "IBM Plex Sans",
            24.0,
            frame,
            (1.0, 1.0),
            image,
        )
        .unwrap();
        assert!(c.x + c.width <= 381 && c.x + c.width > 360, "{c:?}");
        assert!(c.y + c.height <= 181 && c.y > 140, "{c:?}");
        assert!(c.alpha.contains(&255), "solid strokes");
        // Twice the size, about twice as wide.
        let big = rasterise(
            "Graft 2026",
            "IBM Plex Sans",
            48.0,
            frame,
            (0.0, 0.0),
            image,
        )
        .unwrap();
        assert!((big.width as f32 / c.width as f32 - 2.0).abs() < 0.15);
        assert!(big.x >= 20 && big.y >= 20, "top left: inside the frame");
        // Mono is wider than Sans for the same text; an unknown family falls back to Sans.
        let mono = rasterise("illicit", "IBM Plex Mono", 24.0, frame, (0.0, 0.0), image).unwrap();
        let sans = rasterise("illicit", "IBM Plex Sans", 24.0, frame, (0.0, 0.0), image).unwrap();
        assert!(mono.width > sans.width);
        let unknown = rasterise("illicit", "No Such Font", 24.0, frame, (0.0, 0.0), image).unwrap();
        assert_eq!(unknown, sans);
        // Nothing to draw.
        assert!(rasterise("  ", "IBM Plex Sans", 24.0, frame, (0.0, 0.0), image).is_none());
        assert_eq!(&families()[..2], &BUILT_IN.map(String::from));
    }
}
