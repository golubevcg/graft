//! The line under a node's name: its settings that differ from their defaults, the biggest
//! change first, e.g. "Exp +0.35 · Temp +6 · Contrast +12". It shows only whole values, then
//! "+N" for the rest. It is set in IBM Plex Mono, whose characters are all 0.6 em wide, so
//! widths are counted in characters.

use graft_core::{Node, NodeKind, ParamKind, Value};

/// IBM Plex Mono's advance, in ems.
pub const CHAR_EM: f32 = 0.6;
/// The summary's font size and line height (base units).
pub const FONT: f32 = 11.5;
pub const LINE: f32 = 14.0;
/// Between two values.
const SEP: &str = " · ";

/// One changed setting.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub text: String,
    /// How far from its default (a fraction of its range; other kinds of settings 0.2).
    weight: f64,
}

impl Item {
    /// Text that is no setting (a double-click on it resets nothing).
    pub fn plain(text: String) -> Item {
        Item {
            key: String::new(),
            text,
            weight: 0.0,
        }
    }
}

/// A piece of the summary where it is drawn: a value (its setting's `key`), a separator, or
/// "+N" (`key` empty), at a column and line (in characters).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub key: String,
    pub text: String,
    pub col: usize,
    pub line: usize,
}

/// Shorter names for the long labels.
fn short(label: &str) -> &str {
    match label {
        "Exposure" => "Exp",
        "Temperature" => "Temp",
        "Saturation" => "Sat",
        "Luminance" => "Lum",
        "Distortion" => "Dist",
        "Vignetting" => "Vign",
        "Roughness" => "Rough",
        "Roundness" => "Round",
        "Smoothness" => "Smooth",
        "Blackpoint" => "Black pt",
        "Whitepoint" => "White pt",
        "Multiply" => "Mult",
        "Horizontal" => "X",
        "Vertical" => "Y",
        "Dilate px" => "Dilate",
        "Blur px" => "Blur",
        "Width %" => "Width",
        "Height %" => "Height",
        "Reach %" => "Reach",
        "Zoom %" => "Zoom",
        "Position %" => "Pos",
        "Centre X %" => "X",
        "Centre Y %" => "Y",
        "White (EV)" => "White",
        "Long edge" => "Edge",
        other => other,
    }
}

/// A section's name before a label that more than one section has ("Shad Gain"); none for
/// the master section.
fn section_prefix(title: &str) -> &str {
    match title {
        "Master" => "",
        "Shadows" => "Shad",
        "Midtones" => "Mid",
        "Highlights" => "High",
        "Saturation" => "Sat",
        "Luminance" => "Lum",
        other => other,
    }
}

/// A number as short as it reads: the decimals its step needs (at most 3) without trailing
/// zeros; signed if the setting can go below zero.
fn number(v: f64, step: f64, signed: bool) -> String {
    let decimals = if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else {
        3
    };
    let mut s = format!("{v:.decimals$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        s = "0".into();
    }
    if signed && !s.starts_with('-') && s != "0" {
        s.insert(0, '+');
    }
    s
}

/// `node`'s changed settings, the biggest change first. None for a node that changes nothing
/// (a Develop preset's Vignette at 0 is untouched, not "Amount 0").
pub fn items(node: &Node) -> Vec<Item> {
    if let Some(items) = mask_items(node) {
        return items;
    }
    if node.kind == NodeKind::Film {
        return film_items(node);
    }
    if node.kind.is_neutral(&node.params) {
        return Vec::new();
    }
    let spec = node.kind.spec();
    let count = |label: &str| spec.params().filter(|p| p.label == label).count();
    let mut out = Vec::new();
    // Nodes whose settings read better summed up (see `special`).
    let (skip, extra) = special(node);
    out.extend(extra);
    for section in spec.sections {
        for p in section.params {
            let Some(value) = node.params.get(p.key) else {
                continue;
            };
            if *value == p.default_value()
                || !node.kind.shows(&node.params, p.key)
                || skip.contains(&p.key)
            {
                continue;
            }
            let mut name = short(p.label).to_string();
            if count(p.label) > 1 {
                let prefix = section_prefix(section.title);
                if !prefix.is_empty() {
                    name = format!("{prefix} {name}");
                }
            }
            let (text, weight) = match (&p.kind, value) {
                (
                    ParamKind::Float {
                        min,
                        max,
                        step,
                        default,
                        ..
                    },
                    Value::Float(v),
                ) => (
                    format!("{name} {}", number(*v, *step, *min < 0.0)),
                    (v - default).abs() / (max - min).max(1e-9),
                ),
                (ParamKind::Choice { options, .. }, Value::Choice(id)) => (
                    options
                        .iter()
                        .find(|o| o.id == id)
                        .map_or_else(|| id.clone(), |o| o.label.to_string()),
                    0.2,
                ),
                (ParamKind::Bool { .. }, Value::Bool(true)) => (name, 0.2),
                (ParamKind::Bool { .. }, Value::Bool(false)) => {
                    (format!("No {}", name.to_lowercase()), 0.2)
                }
                (ParamKind::Curve, _) => (format!("{name} curve"), 0.2),
                // Text in quotes (its start, if long); a font by name.
                (ParamKind::Text { .. }, Value::Text(s) | Value::Choice(s)) => {
                    let short: String = s.chars().take(18).collect();
                    let more = if s.chars().count() > 18 { "…" } else { "" };
                    (format!("\u{201c}{short}{more}\u{201d}"), 0.5)
                }
                (ParamKind::Font { .. }, Value::Text(s) | Value::Choice(s)) => (s.clone(), 0.2),
                _ => continue,
            };
            out.push(Item {
                key: p.key.to_string(),
                text,
                weight,
            });
        }
    }
    // Mix (not in a section): when not all of it shows.
    if node.kind.mixable()
        && let Some(Value::Float(m)) = node.params.get("mix")
        && *m != 100.0
    {
        out.push(Item {
            key: "mix".into(),
            text: format!("Mix {}", number(*m, 1.0, false)),
            weight: (100.0 - m) / 100.0,
        });
    }
    // Stable: equal changes keep the node's own order.
    out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    // A Preset node no longer following its preset says so, last.
    if node.preset.as_ref().is_some_and(|l| !l.linked) {
        out.push(Item::plain("detached".into()));
    }
    out
}

/// A mask that makes one says what it is, the most telling value first, its defaults too
/// ("From top · 40% · Feather 30"): every mask has a shape, changed or not.
fn mask_items(node: &Node) -> Option<Vec<Item>> {
    let (p, k) = (&node.params, node.kind);
    let f = |key: &str| p.float(k, key);
    let n = |v: f64| number(v, 1.0, false);
    let item = |key: &str, text: String| Item {
        key: key.into(),
        text,
        weight: 0.0,
    };
    let mut out = match k {
        NodeKind::LinearMask => {
            let from = match f("angle").round() as i64 {
                0 => "From top".to_string(),
                90 => "From right".into(),
                -90 => "From left".into(),
                180 | -180 => "From bottom".into(),
                a => format!("From {a}°"),
            };
            vec![
                item("angle", from),
                item("position", format!("{}%", n(f("position")))),
                item("feather", format!("Feather {}", n(f("feather")))),
            ]
        }
        NodeKind::RadialMask => {
            let mut v = vec![
                item("width", format!("{}×{}%", n(f("width")), n(f("height")))),
                item("feather", format!("Feather {}", n(f("feather")))),
            ];
            if f("x") != 50.0 || f("y") != 50.0 {
                v.push(item("x", format!("At {},{}", n(f("x")), n(f("y")))));
            }
            v
        }
        NodeKind::LuminanceMask => vec![
            item("low", format!("Lum {}–{}", n(f("low")), n(f("high")))),
            item("smoothness", format!("Smooth {}", n(f("smoothness")))),
        ],
        NodeKind::ColourRangeMask => {
            let mut v = vec![item(
                "hue",
                format!("Hue {}±{}", n(f("hue")), n(f("range"))),
            )];
            if f("saturation") > 0.0 {
                v.push(item("saturation", format!("Sat >{}", n(f("saturation")))));
            }
            v.push(item("smoothness", format!("Smooth {}", n(f("smoothness")))));
            v
        }
        NodeKind::BezierMask => {
            let points = match &node.shape {
                Some(graft_core::Shape::Bezier(points)) => points.len(),
                _ => 0,
            };
            vec![
                Item::plain(match points {
                    0 => "Not drawn yet".into(),
                    1 => "1 point".into(),
                    n => format!("{n} points"),
                }),
                item("feather", format!("Feather {}", n(f("feather")))),
            ]
        }
        NodeKind::PaintMask => {
            let strokes = match &node.shape {
                Some(graft_core::Shape::Paint(strokes)) => strokes.len(),
                _ => 0,
            };
            vec![Item::plain(match strokes {
                0 => "Not painted yet".into(),
                1 => "1 stroke".into(),
                n => format!("{n} strokes"),
            })]
        }
        _ => return None,
    };
    if p.bool(k, "invert") {
        out.push(item("invert", "Inverted".into()));
    }
    Some(out)
}

/// Film says which film first, always ("Warm 400 · 35mm"), then what is changed in the order
/// of its sections, in a film's words ("Push +1 · Grain 40"); a section that is off as "No
/// grain", the print off as "Negative". With no film in it: the curve it gives a RAW's light
/// (nothing on a picture).
fn film_items(node: &Node) -> Vec<Item> {
    if node.no_film() {
        let idle = node.kind.is_neutral(&node.params);
        return match idle {
            true => Vec::new(),
            false => vec![Item::plain("Standard curve".into())],
        };
    }
    let (p, k) = (&node.params, NodeKind::Film);
    let stock = graft_core::film::stock(p.choice(k, "stock"));
    let format = graft_core::film::FORMATS
        .iter()
        .find(|f| f.0 == p.choice(k, "format"))
        .map_or("", |f| f.1.split(" (").next().unwrap_or(f.1));
    let item = |key: &str, text: String| Item {
        key: key.into(),
        text,
        weight: 0.0,
    };
    let mut out = vec![
        item("stock", stock.short.clone()),
        item("format", format.into()),
    ];
    // A slider away from its default, as `name` and its value.
    let changed = |key: &str| {
        let spec = k.spec().param(key)?;
        let v = p.float(k, key);
        (Value::Float(v) != spec.default_value() && k.shows(p, key)).then_some(v)
    };
    let slider = |out: &mut Vec<Item>, key: &str, name: &str, step: f64, signed: bool| {
        if let Some(v) = changed(key) {
            out.push(item(key, format!("{name} {}", number(v, step, signed))));
        }
    };
    slider(&mut out, "exposure", "Exp", 0.1, true);
    match changed("push") {
        Some(v) if v > 0.0 => out.push(item("push", format!("Push +{}", number(v, 1.0, false)))),
        Some(v) => out.push(item("push", format!("Pull {}", number(-v, 1.0, false)))),
        None => {}
    }
    if !p.bool(k, "halation") {
        out.push(item("halation", "No halation".into()));
    } else {
        slider(&mut out, "halation_amount", "Halation", 1.0, false);
        slider(&mut out, "halation_radius", "Radius", 1.0, false);
    }
    if !p.bool(k, "grain") {
        out.push(item("grain", "No grain".into()));
    } else {
        slider(&mut out, "grain_amount", "Grain", 1.0, false);
        slider(&mut out, "grain_size", "Size", 1.0, false);
        slider(&mut out, "grain_colour", "Colour", 1.0, false);
    }
    if !p.bool(k, "print") {
        out.push(item("print", "Negative".into()));
    } else {
        if p.choice(k, "paper") != stock.paper {
            let paper = graft_core::film::paper(p.choice(k, "paper"));
            out.push(item("paper", paper.label.clone()));
        }
        slider(&mut out, "print_exposure", "Print", 0.1, true);
        slider(&mut out, "cyan", "C", 0.5, true);
        slider(&mut out, "magenta", "M", 0.5, true);
        slider(&mut out, "yellow", "Y", 0.5, true);
        slider(&mut out, "grade", "Grade", 0.5, false);
        slider(&mut out, "bloom", "Bloom", 1.0, false);
    }
    if let Some(m) = changed("mix") {
        out.push(item("mix", format!("Mix {}", number(m, 1.0, false))));
    }
    out
}

/// Settings a node's summary leaves out, and what it says instead: Crop's hidden frame as
/// "Cropped" (its aids, the lock, not at all; no Auto-crop as "Empty corners"); a Border preset
/// by name ("Even 4" when it isn't the default size), its sides only when Custom.
fn special(node: &Node) -> (Vec<&'static str>, Vec<Item>) {
    let p = &node.params;
    let k = node.kind;
    let item = |text: String, weight: f64| Item {
        key: String::new(),
        text,
        weight,
    };
    match k {
        NodeKind::Crop => {
            let mut extra = Vec::new();
            if p.float(k, "zoom") != 100.0 {
                extra.push(item("Cropped".into(), 0.3));
            }
            if !p.bool(k, "constrain") {
                extra.push(item("Empty corners".into(), 0.1));
            }
            (vec!["lock", "constrain"], extra)
        }
        NodeKind::Border => {
            let sides = ["top", "right", "bottom", "left"];
            let mut skip = vec!["link", "preset"];
            let mut extra = Vec::new();
            match p.choice(k, "preset") {
                "custom" => {}
                "even" => {
                    skip.extend(sides);
                    let top = p.float(k, "top");
                    if top != 2.5 {
                        extra.push(Item {
                            key: "top".into(),
                            text: format!("Even {}", number(top, 0.5, false)),
                            weight: 0.3,
                        });
                    }
                }
                id => {
                    skip.extend(sides);
                    let label = if id == "gallery" {
                        "Gallery"
                    } else {
                        "Polaroid-ish"
                    };
                    extra.push(item(label.into(), 0.3));
                }
            }
            (skip, extra)
        }
        // Perspective, not a place: "Vert" and "Horiz", not "Y" and "X".
        NodeKind::Transform => {
            let mut extra = Vec::new();
            for (key, name) in [("vertical", "Vert"), ("horizontal", "Horiz")] {
                let v = p.float(k, key);
                if v != 0.0 {
                    extra.push(Item {
                        key: key.into(),
                        text: format!("{name} {}", number(v, 1.0, true)),
                        weight: v.abs() / 200.0,
                    });
                }
            }
            (vec!["vertical", "horizontal"], extra)
        }
        _ => (Vec::new(), Vec::new()),
    }
}

/// Lays `items` out in up to `lines` lines of `cols` characters: whole values only, and "+N"
/// for those that don't fit.
pub fn place(items: &[Item], cols: usize, lines: usize) -> Vec<Placed> {
    let mut out = Vec::new();
    let (mut col, mut line) = (0usize, 0usize);
    let width = |s: &str| s.chars().count();
    let more = |n: usize| format!("+{n}");
    let n = items.len();
    for (i, item) in items.iter().enumerate() {
        let lead = if col > 0 { width(SEP) } else { 0 };
        let rest = n - i - 1;
        let last_line = line + 1 >= lines;
        // On the last line, room for "+rest" after it too.
        let tail = if last_line && rest > 0 {
            width(SEP) + width(&more(rest))
        } else {
            0
        };
        if col + lead + width(&item.text) + tail <= cols {
            if lead > 0 {
                out.push(Placed {
                    key: String::new(),
                    text: SEP.into(),
                    col,
                    line,
                });
                col += lead;
            }
            out.push(Placed {
                key: item.key.clone(),
                text: item.text.clone(),
                col,
                line,
            });
            col += width(&item.text);
            continue;
        }
        if !last_line && col > 0 && width(&item.text) <= cols {
            // Onto the next line, and try again there.
            line += 1;
            col = 0;
            let rest = n - i - 1;
            let tail = if line + 1 >= lines && rest > 0 {
                width(SEP) + width(&more(rest))
            } else {
                0
            };
            if width(&item.text) + tail <= cols {
                out.push(Placed {
                    key: item.key.clone(),
                    text: item.text.clone(),
                    col,
                    line,
                });
                col += width(&item.text);
                continue;
            }
        }
        // The rest as "+N".
        if col > 0 {
            out.push(Placed {
                key: String::new(),
                text: SEP.into(),
                col,
                line,
            });
            col += width(SEP);
        }
        out.push(Placed {
            key: String::new(),
            text: more(n - i),
            col,
            line,
        });
        break;
    }
    out
}

/// How many lines `placed` takes.
/// One line of whole values, as many as fit, with no count of the rest (a closed mask card's:
/// its first values say what it is, its tooltip the rest); a first value too long is elided.
pub fn place_cut(items: &[Item], cols: usize) -> Vec<Placed> {
    let width = |s: &str| s.chars().count();
    let mut out = Vec::new();
    let mut col = 0;
    for item in items {
        let lead = if col > 0 { width(SEP) } else { 0 };
        let w = width(&item.text);
        if col + lead + w > cols {
            if col == 0 && cols > 1 {
                let cut: String = item.text.chars().take(cols - 1).collect();
                out.push(Placed {
                    key: item.key.clone(),
                    text: format!("{cut}…"),
                    col: 0,
                    line: 0,
                });
            }
            break;
        }
        if lead > 0 {
            out.push(Placed {
                key: String::new(),
                text: SEP.into(),
                col,
                line: 0,
            });
            col += lead;
        }
        out.push(Placed {
            key: item.key.clone(),
            text: item.text.clone(),
            col,
            line: 0,
        });
        col += w;
    }
    out
}

pub fn line_count(placed: &[Placed]) -> usize {
    placed.iter().map(|p| p.line + 1).max().unwrap_or(0)
}

/// Every changed setting, one per line (the summary's tooltip).
pub fn full_text(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| i.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How many characters fit in `width` base units.
pub fn columns(width: f32) -> usize {
    (width / (FONT * CHAR_EM)).floor().max(0.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::{NodeId, NodeKind, Params};

    fn node(kind: NodeKind, values: &[(&str, Value)]) -> Node {
        Node {
            id: NodeId(1),
            kind,
            version: kind.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::with(values).complete(kind).unwrap(),
            shape: None,
            name: None,
            preset: None,
        }
    }

    fn texts(placed: &[Placed]) -> String {
        let mut lines = vec![String::new(); line_count(placed)];
        for p in placed {
            let l = &mut lines[p.line];
            while l.chars().count() < p.col {
                l.push(' ');
            }
            l.push_str(&p.text);
        }
        lines.join("\n")
    }

    #[test]
    fn changed_settings_biggest_first() {
        let exposure = node(
            NodeKind::Exposure,
            &[("ev", 0.45.into()), ("whites", (-12.0).into())],
        );
        let items = items(&exposure);
        // 0.45 of a 6 EV range is more than 12 of 200.
        assert_eq!(
            items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["Exp +0.45", "Whites -12"]
        );
        assert!(super::items(&node(NodeKind::Exposure, &[])).is_empty());
        // Factors unsigned, offsets signed; repeated labels get their section.
        let cc = node(
            NodeKind::ColourCorrect,
            &[
                ("master_saturation", 1.2.into()),
                ("shadows_gain", 0.8.into()),
                ("highlights_offset", 0.05.into()),
            ],
        );
        let t: Vec<_> = super::items(&cc).into_iter().map(|i| i.text).collect();
        assert_eq!(t, ["Sat 1.2", "Shad Gain 0.8", "High Offset +0.05"]);
        // Choices by their label, switches by name.
        let f = node(
            NodeKind::MaskFilter,
            &[("invert", true.into()), ("blur", 12.5.into())],
        );
        let t: Vec<_> = super::items(&f).into_iter().map(|i| i.text).collect();
        assert_eq!(t, ["Invert", "Blur 12.5"]);
        let g = node(
            NodeKind::Grade,
            &[("black_clamp", false.into()), ("gain", 1.2.into())],
        );
        assert!(super::items(&g).iter().any(|i| i.text == "No black clamp"));
        // No film: the curve a RAW's light gets, nothing on a picture.
        let none = |input: &'static str| {
            let f = node(
                NodeKind::Film,
                &[("stock", "none".into()), ("input", input.into())],
            );
            super::items(&f).first().map(|i| i.text.clone())
        };
        assert_eq!(none("scene").as_deref(), Some("Standard curve"));
        assert_eq!(none("display"), None);
        let c = node(
            NodeKind::Contrast,
            &[("contrast", 10.0.into()), ("response", "soft".into())],
        );
        assert!(super::items(&c).iter().any(|i| i.text == "Soft"));
        // A node that changes nothing says nothing (Grain at 0, a Soft response at 0 contrast).
        let grain = node(
            NodeKind::Grain,
            &[("amount", 0.0.into()), ("size", 80.0.into())],
        );
        assert!(super::items(&grain).is_empty());
        let c = node(NodeKind::Contrast, &[("response", "soft".into())]);
        assert!(super::items(&c).is_empty());
    }

    #[test]
    fn masks_say_what_they_are_first() {
        let t = |n: &Node| {
            items(n)
                .into_iter()
                .map(|i| i.text)
                .collect::<Vec<_>>()
                .join(" · ")
        };
        assert_eq!(
            t(&node(NodeKind::LinearMask, &[])),
            "From top · 40% · Feather 30"
        );
        assert_eq!(
            t(&node(
                NodeKind::LinearMask,
                &[("angle", (-90.0).into()), ("invert", true.into())]
            )),
            "From left · 40% · Feather 30 · Inverted"
        );
        assert_eq!(
            t(&node(NodeKind::ColourRangeMask, &[])),
            "Hue 210±30 · Sat >10 · Smooth 30"
        );
        assert_eq!(
            t(&node(NodeKind::RadialMask, &[("x", 30.0.into())])),
            "60×60% · Feather 50 · At 30,50"
        );
        assert_eq!(t(&node(NodeKind::PaintMask, &[])), "Not painted yet");
        // Cut cleanly on a half-width card: whole values, then the count.
        let placed = place_cut(&items(&node(NodeKind::LinearMask, &[])), 16);
        assert_eq!(texts(&placed), "From top · 40%");
        let placed = place_cut(&items(&node(NodeKind::LinearMask, &[])), 7);
        assert_eq!(texts(&placed), "From t…");
    }

    #[test]
    fn film_says_which_film_then_what_changed() {
        let t = |values: &[(&str, Value)]| {
            items(&node(NodeKind::Film, values))
                .into_iter()
                .map(|i| i.text)
                .collect::<Vec<_>>()
                .join(" · ")
        };
        assert_eq!(t(&[]), "Warm 400 · 35mm");
        assert_eq!(
            t(&[("push", 1.0.into()), ("grain_amount", 40.0.into())]),
            "Warm 400 · 35mm · Push +1 · Grain 40"
        );
        assert_eq!(
            t(&[
                ("stock", "mono-400".into()),
                // Its own paper (choosing the stock brings it).
                ("paper", "fibre-neutral".into()),
                ("format", "120".into()),
                ("push", (-1.0).into()),
                ("grade", 3.0.into()),
                // Hidden on a black-and-white print: not said.
                ("cyan", 5.0.into()),
            ]),
            "Mono 400 · 120 · Pull 1 · Grade 3"
        );
        assert_eq!(
            t(&[
                ("halation", false.into()),
                ("print", false.into()),
                ("bloom", 30.0.into()),
            ]),
            "Warm 400 · 35mm · No halation · Negative"
        );
        assert_eq!(
            t(&[
                ("paper", "fibre-warm".into()),
                ("print_exposure", 0.5.into())
            ]),
            "Warm 400 · 35mm · Warm fibre · Print +0.5"
        );
    }

    #[test]
    fn cut_to_whole_values() {
        let item = |t: &str| Item {
            key: t.into(),
            text: t.into(),
            weight: 0.0,
        };
        let items = [
            item("Exp +0.35"),
            item("Temp +6"),
            item("Contrast +12"),
            item("Tint -3"),
        ];
        // Everything fits on a wide line.
        assert_eq!(
            texts(&place(&items, 60, 1)),
            "Exp +0.35 · Temp +6 · Contrast +12 · Tint -3"
        );
        // 28 characters: two values, then the count of the rest.
        assert_eq!(texts(&place(&items, 28, 1)), "Exp +0.35 · Temp +6 · +2");
        // Several lines.
        assert_eq!(
            texts(&place(&items, 24, 3)),
            "Exp +0.35 · Temp +6\nContrast +12 · Tint -3"
        );
        assert_eq!(texts(&place(&items, 14, 2)), "Exp +0.35\nTemp +6 · +2");
        // Too narrow for even one: only the count.
        assert_eq!(texts(&place(&items, 6, 1)), "+4");
        let placed = place(&items, 28, 1);
        assert_eq!(placed[1].col, 9, "the separator after the first value");
        assert_eq!(placed[1].key, "");
        assert_eq!(columns(181.0), 26);
    }
}
