//! Parsing the lensfun database (format version 2, see `lensfun/lensfun-database.dtd`).

/// A camera body: names, mount and sensor size.
#[derive(Clone, Debug)]
pub struct Camera {
    /// Maker names: the official one first, then translations (e.g. "Ricoh").
    pub makers: Vec<String>,
    pub models: Vec<String>,
    pub mount: String,
    /// Sensor crop factor relative to 36 × 24 mm.
    pub crop: f32,
}

/// A mount, and the mounts whose lenses fit it through an adapter.
#[derive(Clone, Debug)]
pub struct Mount {
    pub name: String,
    pub compat: Vec<String>,
}

/// How a lens projects the scene. Only rectilinear lenses are corrected (fisheye projections
/// would need a projection change, not just un-distortion).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Rectilinear,
    Other,
}

/// One lens and its calibration.
#[derive(Clone, Debug)]
pub struct Lens {
    pub makers: Vec<String>,
    pub models: Vec<String>,
    pub mounts: Vec<String>,
    /// Crop factor and aspect ratio (long / short side) of the calibration images.
    pub crop: f32,
    pub aspect: f32,
    pub projection: Projection,
    /// Distortion per focal length: the factor `r_d / r_u` as a polynomial in `r_u`,
    /// coefficients of r⁰…r⁴ (ptlens, poly3 and poly5 all fit this form).
    pub distortion: Vec<(f32, [f32; 5])>,
    /// Colour fringes per focal length: red and blue factors `r_c / r_g` as `v + c r + b r²`.
    pub tca: Vec<(f32, [[f32; 3]; 2])>,
    pub vignetting: Vec<Vignetting>,
}

/// Vignetting measured at one focal length, aperture and focus distance (PA model).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vignetting {
    pub focal: f32,
    pub aperture: f32,
    pub distance: f32,
    pub k: [f32; 3],
}

#[derive(Debug, Default)]
pub struct Database {
    pub cameras: Vec<Camera>,
    pub lenses: Vec<Lens>,
    pub mounts: Vec<Mount>,
}

impl Database {
    /// Parses lensfun XML files and merges them into one database. Unreadable files and
    /// entries are skipped (the database is data from many contributors).
    pub fn parse<'a>(files: impl IntoIterator<Item = &'a str>) -> Database {
        let mut db = Database::default();
        for text in files {
            // The files name lensfun's DTD (which isn't needed to read them).
            let options = roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            };
            let Ok(doc) = roxmltree::Document::parse_with_options(text, options) else {
                continue;
            };
            for node in doc.root_element().children().filter(|n| n.is_element()) {
                match node.tag_name().name() {
                    "mount" => {
                        if let Some(m) = parse_mount(node) {
                            db.mounts.push(m);
                        }
                    }
                    "camera" => {
                        if let Some(c) = parse_camera(node) {
                            db.cameras.push(c);
                        }
                    }
                    "lens" => {
                        if let Some(l) = parse_lens(node) {
                            db.lenses.push(l);
                        }
                    }
                    _ => {}
                }
            }
        }
        db
    }
}

fn text(node: roxmltree::Node) -> Option<String> {
    let t = node.text()?.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// The texts of child elements called `name`: the one without `lang` first.
fn names(node: roxmltree::Node, name: &str) -> Vec<String> {
    let mut plain = Vec::new();
    let mut translated = Vec::new();
    for child in node.children().filter(|c| c.has_tag_name(name)) {
        if let Some(t) = text(child) {
            if child.attribute("lang").is_some() {
                translated.push(t);
            } else {
                plain.push(t);
            }
        }
    }
    plain.extend(translated);
    plain
}

fn child_text(node: roxmltree::Node, name: &str) -> Option<String> {
    node.children()
        .find(|c| c.has_tag_name(name))
        .and_then(text)
}

fn number(node: roxmltree::Node, attribute: &str) -> Option<f32> {
    node.attribute(attribute)?.trim().parse().ok()
}

fn parse_mount(node: roxmltree::Node) -> Option<Mount> {
    Some(Mount {
        name: names(node, "name").into_iter().next()?,
        compat: names(node, "compat"),
    })
}

fn parse_camera(node: roxmltree::Node) -> Option<Camera> {
    Some(Camera {
        makers: names(node, "maker"),
        models: names(node, "model"),
        mount: child_text(node, "mount")?,
        crop: child_text(node, "cropfactor")?.parse().ok()?,
    })
}

fn parse_aspect(s: &str) -> Option<f32> {
    match s.split_once(':') {
        Some((a, b)) => {
            let (a, b): (f32, f32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            (b > 0.0).then(|| a.max(b) / a.min(b))
        }
        None => s.trim().parse().ok(),
    }
}

fn parse_lens(node: roxmltree::Node) -> Option<Lens> {
    let mut lens = Lens {
        makers: names(node, "maker"),
        models: names(node, "model"),
        mounts: names(node, "mount"),
        crop: child_text(node, "cropfactor")?.parse().ok()?,
        aspect: child_text(node, "aspect-ratio")
            .and_then(|s| parse_aspect(&s))
            .unwrap_or(1.5),
        projection: match child_text(node, "type").as_deref() {
            None | Some("rectilinear") => Projection::Rectilinear,
            Some(_) => Projection::Other,
        },
        distortion: Vec::new(),
        tca: Vec::new(),
        vignetting: Vec::new(),
    };
    if lens.models.is_empty() || lens.crop <= 0.0 {
        return None;
    }
    for calibration in node.children().filter(|c| c.has_tag_name("calibration")) {
        for entry in calibration.children().filter(|c| c.is_element()) {
            let Some(focal) = number(entry, "focal") else {
                continue;
            };
            let get = |a: &str, default: f32| number(entry, a).unwrap_or(default);
            match (entry.tag_name().name(), entry.attribute("model")) {
                ("distortion", Some("ptlens")) => {
                    let (a, b, c) = (get("a", 0.0), get("b", 0.0), get("c", 0.0));
                    lens.distortion
                        .push((focal, [1.0 - a - b - c, c, b, a, 0.0]));
                }
                ("distortion", Some("poly3")) => {
                    let k1 = get("k1", 0.0);
                    lens.distortion.push((focal, [1.0 - k1, 0.0, k1, 0.0, 0.0]));
                }
                ("distortion", Some("poly5")) => {
                    let (k1, k2) = (get("k1", 0.0), get("k2", 0.0));
                    lens.distortion.push((focal, [1.0, 0.0, k1, 0.0, k2]));
                }
                ("tca", Some("linear")) => {
                    let (kr, kb) = (get("kr", 1.0), get("kb", 1.0));
                    lens.tca.push((focal, [[kr, 0.0, 0.0], [kb, 0.0, 0.0]]));
                }
                ("tca", Some("poly3")) => {
                    lens.tca.push((
                        focal,
                        [
                            [get("vr", 1.0), get("cr", 0.0), get("br", 0.0)],
                            [get("vb", 1.0), get("cb", 0.0), get("bb", 0.0)],
                        ],
                    ));
                }
                ("vignetting", Some("pa")) => {
                    if let (Some(aperture), Some(distance)) =
                        (number(entry, "aperture"), number(entry, "distance"))
                    {
                        lens.vignetting.push(Vignetting {
                            focal,
                            aperture,
                            distance,
                            k: [get("k1", 0.0), get("k2", 0.0), get("k3", 0.0)],
                        });
                    }
                }
                _ => {}
            }
        }
    }
    lens.distortion.sort_by(|a, b| a.0.total_cmp(&b.0));
    lens.tca.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(lens)
}
