//! GPU tests: every node against its CPU reference, caching, proxy vs full, golden images.
//!
//! They need a GPU. Without one they are skipped (printed), unless `GRAFT_REQUIRE_GPU=1`.
//! Regenerate golden images with `GRAFT_BLESS=1 cargo test -p graft-render`.

use std::f32::consts::TAU;
use std::path::Path;

use graft_core::presets;
use graft_core::{Command, Document, Graph, NodeId, NodeKind, Params, Value};
use graft_render::maths::{self, LinearImage};
use graft_render::{
    Clipped, Gpu, GpuOptions, Loupe, LoupeZoom, Quality, Renderer, SourceImage, ViewTransform,
};

fn gpu() -> Option<Gpu> {
    let required = std::env::var_os("GRAFT_REQUIRE_GPU").is_some();
    match Gpu::new(&GpuOptions::default()) {
        // A software renderer (GitHub's machines have no graphics card): slow, and a little off.
        Ok(gpu) if !required && gpu.is_software() => {
            eprintln!("skipping GPU test: only {}", gpu.describe());
            None
        }
        Ok(gpu) => Some(gpu),
        Err(e) if !required => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn photo(name: &str) -> SourceImage {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../reference/photos")
        .join(name);
    SourceImage::load(&path).unwrap()
}

fn renderer(gpu: &Gpu, source: &SourceImage) -> Renderer {
    Renderer::new(gpu, source, (source.width, source.height))
}

fn params(kind: NodeKind, values: &[(&str, Value)]) -> Params {
    Params::with(values).complete(kind).unwrap()
}

fn chain(nodes: &[(NodeKind, &[(&str, Value)])]) -> Graph {
    Graph::chain(
        &nodes
            .iter()
            .map(|(k, v)| (*k, Params::with(v)))
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

/// The Standard preset from the mockup (without Burn sky, which arrives with masks).
fn standard() -> Graph {
    chain(&[
        (NodeKind::Exposure, &[]),
        (NodeKind::Contrast, &[("contrast", 15.0.into())]),
        (NodeKind::Grain, &[("amount", 15.0.into())]),
        (NodeKind::Border, &[]),
    ])
}

/// Colourful test card: hue sweep across, brightness ramp down, plus pure black and white rows.
fn test_card(w: u32, h: u32) -> SourceImage {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let t = x as f32 / (w - 1) as f32;
            let v = 1.0 - y as f32 / (h - 1) as f32;
            let (r, g, b) = (
                (0.5 + 0.5 * (TAU * t).cos()) * v,
                (0.5 + 0.5 * (TAU * t + 2.1).cos()) * v,
                (0.5 + 0.5 * (TAU * t + 4.2).cos()) * v,
            );
            let px = match y {
                0 => [255, 255, 255],
                1 => [0, 0, 0],
                _ => [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8],
            };
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    SourceImage::from_rgba8("card", w, h, rgba)
}

/// Largest error relative to the reference (absolute below 0.05), and the fraction of
/// channels above `tolerance`.
fn compare(gpu: &LinearImage, cpu: &LinearImage, tolerance: f32) -> (f32, f64) {
    assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height), "size");
    let mut worst = 0.0f32;
    let mut over = 0usize;
    for (a, b) in gpu.rgba.iter().zip(&cpu.rgba) {
        let e = (a - b).abs() / b.abs().max(0.05);
        worst = worst.max(e);
        if e > tolerance {
            over += 1;
        }
    }
    (worst, over as f64 / cpu.rgba.len() as f64)
}

/// A made-up lens profile with strong distortion, fringes and vignetting (APS-C, 3:2).
fn test_profile() -> graft_lens::Correction {
    let diagonal = 43.266_617 / 1.5;
    graft_lens::Correction {
        lens: "Test 18mm".into(),
        // ptlens a = 0.01, b = -0.04, c = 0.02.
        distortion: Some([1.01, 0.02, -0.04, 0.01, 0.0]),
        tca: Some([[1.002, 0.0, 0.0], [0.998, 0.0, 0.0]]),
        vignetting: Some([-0.3, 0.1, -0.05]),
        diagonal_mm: diagonal,
        distortion_unit_mm: diagonal / 1.5f32.hypot(1.0) / 2.0,
        vignetting_unit_mm: diagonal / 2.0,
    }
}

#[test]
fn each_node_matches_cpu_reference() {
    let Some(gpu) = gpu() else { return };
    let graphs = [
        chain(&[
            (
                NodeKind::Lens,
                &[("distortion", 80.0.into()), ("vignetting", 60.0.into())],
            ),
            (
                NodeKind::Exposure,
                &[
                    ("ev", 1.3.into()),
                    ("whites", 60.0.into()),
                    ("blacks", (-40.0).into()),
                ],
            ),
            (
                NodeKind::Contrast,
                &[
                    ("contrast", 60.0.into()),
                    ("shadows", 30.0.into()),
                    ("highlights", (-50.0).into()),
                ],
            ),
            (
                NodeKind::Grain,
                &[
                    ("amount", 80.0.into()),
                    ("size", 0.0.into()),
                    ("roughness", 100.0.into()),
                ],
            ),
            (
                NodeKind::Look,
                &[("contrast", 40.0.into()), ("white", 3.0.into())],
            ),
            (
                NodeKind::Border,
                &[
                    ("top", 8.0.into()),
                    ("right", 8.0.into()),
                    ("bottom", 8.0.into()),
                    ("left", 8.0.into()),
                    ("measure", "each".into()),
                    ("colour", "black".into()),
                ],
            ),
        ]),
        chain(&[
            (
                NodeKind::Exposure,
                &[
                    ("ev", (-1.0).into()),
                    ("whites", (-100.0).into()),
                    ("blacks", 100.0.into()),
                ],
            ),
            (
                NodeKind::Contrast,
                &[("contrast", (-80.0).into()), ("response", "linear".into())],
            ),
            (
                NodeKind::Border,
                &[
                    ("top", 0.5.into()),
                    ("right", 0.5.into()),
                    ("bottom", 0.5.into()),
                    ("left", 0.5.into()),
                    ("colour", "white".into()),
                ],
            ),
            (
                NodeKind::Contrast,
                &[
                    ("contrast", 100.0.into()),
                    ("response", "soft".into()),
                    ("shadows", (-100.0).into()),
                    ("highlights", 100.0.into()),
                ],
            ),
            (
                NodeKind::Grain,
                &[
                    ("amount", 50.0.into()),
                    ("size", 100.0.into()),
                    ("roughness", 0.0.into()),
                ],
            ),
            (
                NodeKind::Look,
                &[("contrast", (-100.0).into()), ("white", 6.0.into())],
            ),
        ]),
        chain(&[
            (
                NodeKind::WhiteBalance,
                &[("temperature", 40.0.into()), ("tint", (-30.0).into())],
            ),
            (
                NodeKind::Vibrance,
                &[
                    ("vibrance", 60.0.into()),
                    ("saturation", (-20.0).into()),
                    ("mix", 40.0.into()),
                ],
            ),
            (
                NodeKind::ColourMixer,
                &[
                    ("hue_red", 50.0.into()),
                    ("hue_blue", (-40.0).into()),
                    ("sat_green", (-70.0).into()),
                    ("sat_orange", 60.0.into()),
                    ("lum_blue", (-80.0).into()),
                    ("lum_yellow", 50.0.into()),
                ],
            ),
            (
                NodeKind::ColourGrading,
                &[
                    ("shadows_sat", 60.0.into()),
                    ("midtones_sat", 30.0.into()),
                    ("highlights_sat", 40.0.into()),
                    ("balance", 30.0.into()),
                    ("blending", 70.0.into()),
                ],
            ),
            (
                NodeKind::Vignette,
                &[
                    ("amount", (-70.0).into()),
                    ("roundness", (-50.0).into()),
                    ("highlights", 50.0.into()),
                ],
            ),
            (
                NodeKind::Sharpen,
                &[
                    ("amount", 120.0.into()),
                    ("radius", 2.5.into()),
                    ("masking", 40.0.into()),
                ],
            ),
            (
                NodeKind::Burn,
                &[("shape", "vignette".into()), ("amount", 60.0.into())],
            ),
            (
                NodeKind::BlackWhite,
                &[
                    ("red", 60.0.into()),
                    ("blue", (-80.0).into()),
                    ("green", 30.0.into()),
                ],
            ),
        ]),
        masked_chain(),
        drawn_chain(),
        mask_tree_chain(),
        colour_range_chain(),
        chain(&[
            (
                NodeKind::Crop,
                &[
                    ("angle", 7.0.into()),
                    ("aspect", "4:5".into()),
                    ("zoom", 130.0.into()),
                    ("x", 40.0.into()),
                    ("y", (-30.0).into()),
                ],
            ),
            (
                NodeKind::Clarity,
                &[
                    ("texture", 60.0.into()),
                    ("clarity", 50.0.into()),
                    ("dehaze", 40.0.into()),
                ],
            ),
            (
                NodeKind::NoiseReduction,
                &[
                    ("luminance", 60.0.into()),
                    ("detail", 30.0.into()),
                    ("colour", 70.0.into()),
                ],
            ),
            (
                NodeKind::ToneCurve,
                &[(
                    "points",
                    Value::Points(vec![[0.0, 0.0], [0.25, 0.18], [0.75, 0.85], [1.0, 1.0]]),
                )],
            ),
        ]),
        chain(&[
            (
                NodeKind::Reformat,
                &[
                    ("aspect", "4:5".into()),
                    ("long_edge", 200.0.into()),
                    ("fit", "pad".into()),
                    ("colour", "black".into()),
                    ("x", (-50.0).into()),
                ],
            ),
            (NodeKind::Exposure, &[("ev", 0.5.into())]),
        ]),
        chain(&[
            (
                NodeKind::Reformat,
                &[
                    ("aspect", "1:1".into()),
                    ("long_edge", 150.0.into()),
                    ("y", 40.0.into()),
                ],
            ),
            // Back up: an enlargement.
            (NodeKind::Reformat, &[("long_edge", 400.0.into())]),
        ]),
        chain(&[
            (
                NodeKind::Grade,
                &[
                    ("blackpoint", 0.02.into()),
                    ("whitepoint", 0.8.into()),
                    ("lift", 0.03.into()),
                    ("gain", 1.2.into()),
                    ("multiply", 0.9.into()),
                    ("offset", (-0.01).into()),
                    ("gamma", 1.3.into()),
                ],
            ),
            (
                NodeKind::ColourCorrect,
                &[
                    ("master_saturation", 1.4.into()),
                    ("master_contrast", 1.2.into()),
                    ("shadows_gain", 0.8.into()),
                    ("shadows_offset", 0.01.into()),
                    ("midtones_gamma", 1.2.into()),
                    ("midtones_contrast", 0.8.into()),
                    ("highlights_gain", 1.1.into()),
                    ("highlights_saturation", 0.6.into()),
                ],
            ),
            (
                NodeKind::Grade,
                &[
                    ("gamma", 0.7.into()),
                    ("offset", (-0.05).into()),
                    ("black_clamp", false.into()),
                    ("white_clamp", true.into()),
                ],
            ),
        ]),
        chain(&[
            (
                NodeKind::Clarity,
                &[
                    ("texture", (-50.0).into()),
                    ("clarity", (-60.0).into()),
                    ("dehaze", (-40.0).into()),
                ],
            ),
            (
                NodeKind::ToneCurve,
                &[(
                    "points",
                    Value::Points(vec![[0.0, 0.1], [0.5, 0.7], [1.0, 0.6]]),
                )],
            ),
        ]),
        chain(&[(
            NodeKind::Label,
            &[
                ("text", "Southbank 2026".into()),
                ("size", 9.0.into()),
                ("colour", "light".into()),
                ("opacity", 80.0.into()),
                ("anchor", "top_left".into()),
            ],
        )]),
        chain(&[(
            NodeKind::Border,
            &[("bottom", 14.0.into()), ("colour", "warm".into())],
        )]),
        chain(&[
            (NodeKind::Border, &[("preset", "gallery".into())]),
            (
                NodeKind::Label,
                &[
                    ("text", "R0000380".into()),
                    ("font", "IBM Plex Mono".into()),
                    ("colour", "black".into()),
                    ("anchor", "bottom".into()),
                    ("in_border", true.into()),
                ],
            ),
        ]),
        chain(&[(
            NodeKind::Transform,
            &[
                ("vertical", 40.0.into()),
                ("horizontal", (-25.0).into()),
                ("rotate", 3.0.into()),
                ("aspect", 20.0.into()),
                ("scale", 92.0.into()),
                ("x", 10.0.into()),
            ],
        )]),
        chain(&[
            (
                NodeKind::Crop,
                &[
                    ("angle", (-12.0).into()),
                    ("aspect", "custom".into()),
                    ("ratio", 1.3.into()),
                    ("constrain", false.into()),
                    ("zoom", 110.0.into()),
                    ("x", 30.0.into()),
                ],
            ),
            (
                NodeKind::Border,
                &[
                    ("top", 3.0.into()),
                    ("right", 5.0.into()),
                    ("bottom", 12.0.into()),
                    ("left", 1.0.into()),
                    ("colour", "black".into()),
                ],
            ),
        ]),
        // Film: each kind of print, pushed and pulled, the negative alone.
        chain(&[
            (NodeKind::Exposure, &[("ev", 1.5.into())]),
            (NodeKind::Film, &[]),
            (NodeKind::Exposure, &[("ev", (-2.0).into())]),
            (
                NodeKind::Film,
                &[
                    ("stock", "vivid-slide-100".into()),
                    ("exposure", (-1.5).into()),
                    ("push", 2.0.into()),
                    ("print_exposure", 0.7.into()),
                    ("cyan", (-6.0).into()),
                    ("yellow", 9.5.into()),
                    ("mix", 70.0.into()),
                ],
            ),
        ]),
        chain(&[
            (
                NodeKind::Film,
                &[
                    ("stock", "mono-400".into()),
                    ("paper", "fibre-warm".into()),
                    ("grade", 3.5.into()),
                    ("push", (-1.0).into()),
                ],
            ),
            (NodeKind::Exposure, &[("ev", 2.5.into())]),
            (
                NodeKind::Film,
                &[
                    ("stock", "tungsten-cine-500".into()),
                    ("paper", "fibre-neutral".into()),
                    ("exposure", 2.0.into()),
                ],
            ),
            (
                NodeKind::Film,
                &[
                    ("stock", "neutral-fine-160".into()),
                    ("print", false.into()),
                ],
            ),
        ]),
    ];
    let mut sources = [
        test_card(256, 64),
        photo("R0000451-spire.jpg").crop(600, 700, 320, 240),
    ];
    for source in &mut sources {
        source.lens = Some(test_profile());
    }
    for source in &sources {
        let mut r = renderer(&gpu, source);
        // Compare node maths, not decoding: start the CPU from the GPU's linear source.
        let linear = r.readback_output(&Graph::default(), None, Quality::Full);
        for graph in &graphs {
            let mut input = linear.clone();
            for node in graph.chain_order() {
                let gpu_out = r.readback_output(graph, Some(node.id), Quality::Full);
                // Each node on its own (with its mask), from the GPU's own (f16) input to it...
                let plan = maths::MaskPlan::for_node(graph, node);
                let cpu_out = if node.kind == NodeKind::Label {
                    // A label in a border's band needs that border (the graph's).
                    let size = (input.width, input.height);
                    let border = graph
                        .border_before(node.id)
                        .map(|b| graft_core::border_widths_of(&b.params, size));
                    let out = maths::LabelNode::new(&node.params, size, border).apply(&input);
                    maths::mix_over(&input, out, maths::node_mix(node))
                } else {
                    maths::apply_node(node, plan.as_ref(), &input, source.lens.as_ref())
                };
                // ...within f16 output rounding (~5e-4) plus GPU transcendental precision.
                // Clarity and Noise Reduction blur through a pyramid stored as half floats,
                // whose rounding on the GPU is the driver's (NVIDIA truncates): looser.
                // Film stores its density as half floats too, and a density's last bit is
                // ~0.6% after the print's contrast.
                let tolerance = match node.kind {
                    NodeKind::Clarity | NodeKind::NoiseReduction => 1e-2,
                    NodeKind::Film => 2e-2,
                    _ => 2e-3,
                };
                let (worst, over) = compare(&gpu_out, &cpu_out, tolerance);
                // Grain picks lattice cells with floor(); exact ties can round differently.
                let allowed = match node.kind {
                    NodeKind::Grain => 1e-4,
                    NodeKind::Film => 1e-3,
                    _ => 0.0,
                };
                assert!(
                    over <= allowed,
                    "{} / node {} {:?}: worst relative error {worst}, {:.4}% over tolerance",
                    source.name,
                    node.id.0,
                    node.kind,
                    over * 100.0
                );
                input = gpu_out;
            }
            // The whole chain in f32 on the CPU stays close to the f16 GPU chain.
            let last = graph.last();
            let (worst, over) = compare(
                &r.readback_output(graph, last, Quality::Full),
                &maths::render_cpu_with(graph, last, &linear, source.lens.as_ref()),
                1e-2,
            );
            assert!(
                over <= 1e-3,
                "{}: whole chain worst {worst}, {:.4}% over tolerance",
                source.name,
                over * 100.0
            );
            // Each mask, viewed.
            for mask in graph.nodes().iter().filter(|n| n.kind.is_mask()) {
                let (worst, over) = compare(
                    &r.readback_output(graph, Some(mask.id), Quality::Full),
                    &maths::render_cpu_with(graph, Some(mask.id), &linear, source.lens.as_ref()),
                    1e-2,
                );
                assert!(
                    over <= 1e-3,
                    "{}: mask {:?} worst {worst}, {:.4}% over tolerance",
                    source.name,
                    mask.kind,
                    over * 100.0
                );
            }
        }
    }
}

/// Exposure through a Bezier mask (a curved triangle, feathered) and Contrast through a Paint
/// mask (a long zig-zag stroke, partly erased).
fn drawn_chain() -> Graph {
    use graft_core::{BezierPoint, Shape, Stroke};
    let base = chain(&[
        (NodeKind::Exposure, &[("ev", 1.0.into())]),
        (NodeKind::Contrast, &[("contrast", 60.0.into())]),
    ]);
    let mut doc = Document::new(base);
    let mut draw = |id: u32, kind, shape: Shape| {
        let m = doc
            .apply(Command::AddMask {
                id: NodeId(id),
                kind,
            })
            .unwrap()
            .unwrap();
        doc.apply(Command::SetShape { id: m, shape }).unwrap();
        m
    };
    let corner = |x, y| BezierPoint {
        at: [x, y],
        before: [0.0, 0.0],
        after: [0.0, 0.0],
    };
    let bezier = draw(
        1,
        NodeKind::BezierMask,
        Shape::Bezier(vec![
            corner(0.2, 0.2),
            BezierPoint {
                at: [0.8, 0.3],
                before: [-0.1, -0.15],
                after: [0.05, 0.2],
            },
            corner(0.5, 0.85),
        ]),
    );
    let zigzag: Vec<[f32; 2]> = (0..40)
        .map(|i| [0.05 + i as f32 * 0.022, if i % 2 == 0 { 0.3 } else { 0.6 }])
        .collect();
    draw(
        2,
        NodeKind::PaintMask,
        Shape::Paint(vec![
            Stroke {
                points: zigzag,
                radius: 0.06,
                hardness: 0.3,
                opacity: 0.9,
                erase: false,
            },
            Stroke {
                points: vec![[0.1, 0.45], [0.9, 0.5]],
                radius: 0.04,
                hardness: 0.8,
                opacity: 1.0,
                erase: true,
            },
        ]),
    );
    doc.apply(Command::SetParam {
        id: bezier,
        key: "feather".into(),
        value: 20.0.into(),
    })
    .unwrap();
    doc.graph().as_ref().clone()
}

/// Masks made of several mask nodes: filters (dilate, erode, small and large blurs, invert)
/// and merges (with a side column, without one, and one turned off), built with the commands
/// the UI uses.
fn mask_tree_chain() -> Graph {
    use graft_core::{BezierPoint, Shape};
    let base = chain(&[
        (NodeKind::Exposure, &[("ev", 1.2.into())]),
        (NodeKind::Contrast, &[("contrast", 70.0.into())]),
        (
            NodeKind::Grade,
            &[("gain", 1.4.into()), ("lift", 0.05.into())],
        ),
    ]);
    let mut doc = Document::new(base);
    let set = |doc: &mut Document, id: NodeId, values: &[(&str, Value)]| {
        for (key, value) in values {
            doc.apply(Command::SetParam {
                id,
                key: key.to_string(),
                value: value.clone(),
            })
            .unwrap();
        }
    };
    let source = |doc: &mut Document, id: NodeId, kind| {
        doc.apply(Command::AddMask { id, kind }).unwrap().unwrap()
    };
    let op = |doc: &mut Document, above: NodeId, kind| {
        doc.apply(Command::AddMaskOp { above, kind })
            .unwrap()
            .unwrap()
    };
    // Exposure: a radial, dilated and softly blurred, minus a Bézier (blurred a lot, so the
    // blur runs on a reduced level), mixed 80%.
    let radial = source(&mut doc, NodeId(1), NodeKind::RadialMask);
    set(
        &mut doc,
        radial,
        &[("width", 50.0.into()), ("feather", 10.0.into())],
    );
    let filter = op(&mut doc, radial, NodeKind::MaskFilter);
    set(
        &mut doc,
        filter,
        &[("dilate", 6.5.into()), ("blur", 5.0.into())],
    );
    let merge = op(&mut doc, filter, NodeKind::MaskMerge);
    set(
        &mut doc,
        merge,
        &[("operation", "subtract".into()), ("mix", 80.0.into())],
    );
    let bezier = source(&mut doc, merge, NodeKind::BezierMask);
    let corner = |x, y| BezierPoint {
        at: [x, y],
        before: [0.0, 0.0],
        after: [0.0, 0.0],
    };
    doc.apply(Command::SetShape {
        id: bezier,
        shape: Shape::Bezier(vec![corner(0.45, 0.1), corner(0.9, 0.4), corner(0.55, 0.9)]),
    })
    .unwrap();
    let soft = op(&mut doc, bezier, NodeKind::MaskFilter);
    set(&mut doc, soft, &[("blur", 40.0.into())]);
    // Contrast: a linear gradient eroded and inverted, then multiplied by a luminance range;
    // a second merge turned off.
    let linear = source(&mut doc, NodeId(2), NodeKind::LinearMask);
    set(
        &mut doc,
        linear,
        &[("angle", 70.0.into()), ("feather", 20.0.into())],
    );
    let erode = op(&mut doc, linear, NodeKind::MaskFilter);
    set(
        &mut doc,
        erode,
        &[("dilate", (-9.0).into()), ("invert", true.into())],
    );
    let times = op(&mut doc, erode, NodeKind::MaskMerge);
    set(&mut doc, times, &[("operation", "multiply".into())]);
    let lum = source(&mut doc, times, NodeKind::LuminanceMask);
    set(
        &mut doc,
        lum,
        &[("low", 20.0.into()), ("smoothness", 100.0.into())],
    );
    let off = op(&mut doc, times, NodeKind::MaskMerge);
    doc.apply(Command::SetEnabled {
        id: off,
        enabled: false,
    })
    .unwrap();
    // Grade: a merge with no side mask yet, then union, difference.
    let radial2 = source(&mut doc, NodeId(3), NodeKind::RadialMask);
    set(&mut doc, radial2, &[("x", 30.0.into())]);
    let lone = op(&mut doc, radial2, NodeKind::MaskMerge);
    set(&mut doc, lone, &[("operation", "difference".into())]);
    let union = op(&mut doc, lone, NodeKind::MaskMerge);
    let linear2 = source(&mut doc, union, NodeKind::LinearMask);
    set(&mut doc, linear2, &[("angle", (-120.0).into())]);
    doc.graph().as_ref().clone()
}

/// Exposure limited by two masks (a Colour Range of blues and a radial; their union), and
/// Black & White sharing the Colour Range: the blues go grey, brightened.
fn colour_range_chain() -> Graph {
    let base = chain(&[
        (NodeKind::Exposure, &[("ev", 1.0.into())]),
        (NodeKind::BlackWhite, &[]),
    ]);
    let mut doc = Document::new(base);
    let mut add = |id: u32, kind, values: &[(&str, Value)]| {
        let m = doc
            .apply(Command::AddMask {
                id: NodeId(id),
                kind,
            })
            .unwrap()
            .unwrap();
        for (key, value) in values {
            doc.apply(Command::SetParam {
                id: m,
                key: key.to_string(),
                value: value.clone(),
            })
            .unwrap();
        }
        (doc.graph().as_ref().clone(), m)
    };
    let (_, blues) = add(
        1,
        NodeKind::ColourRangeMask,
        &[
            ("hue", 220.0.into()),
            ("range", 40.0.into()),
            ("saturation", 20.0.into()),
        ],
    );
    add(
        1,
        NodeKind::RadialMask,
        &[("x", 20.0.into()), ("width", 30.0.into())],
    );
    doc.apply(Command::ShareMask {
        id: NodeId(2),
        mask: blues,
    })
    .unwrap();
    doc.graph().as_ref().clone()
}

#[test]
fn golden_colour_range_union_card() {
    let Some(gpu) = gpu() else { return };
    let g = colour_range_chain();
    assert_eq!(g.masks_of(NodeId(1)).len(), 2);
    assert_eq!(g.mask_users(g.masks_of(NodeId(1))[0].id).len(), 2);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "colour_range_union_card.png",
    );
}

/// Exposure, Contrast and Vibrance, each limited by a different mask (set through commands,
/// as the UI does).
fn masked_chain() -> Graph {
    let base = chain(&[
        (NodeKind::Exposure, &[("ev", 1.2.into())]),
        (NodeKind::Contrast, &[("contrast", 60.0.into())]),
        (NodeKind::Vibrance, &[("saturation", 80.0.into())]),
    ]);
    let mut doc = Document::new(base);
    let mut mask = |id: u32, kind, values: &[(&str, Value)]| {
        let m = doc
            .apply(Command::AddMask {
                id: NodeId(id),
                kind,
            })
            .unwrap()
            .unwrap();
        for (key, value) in values {
            doc.apply(Command::SetParam {
                id: m,
                key: key.to_string(),
                value: value.clone(),
            })
            .unwrap();
        }
    };
    mask(
        1,
        NodeKind::LinearMask,
        &[("angle", 30.0.into()), ("feather", 60.0.into())],
    );
    mask(
        2,
        NodeKind::RadialMask,
        &[
            ("x", 40.0.into()),
            ("width", 70.0.into()),
            ("invert", true.into()),
        ],
    );
    // A soft range: a steep one turns the f16 chain's rounding upstream into visible
    // differences in coverage (each node on its own still matches exactly).
    mask(
        3,
        NodeKind::LuminanceMask,
        &[
            ("low", 30.0.into()),
            ("high", 80.0.into()),
            ("smoothness", 100.0.into()),
        ],
    );
    doc.graph().as_ref().clone()
}

#[test]
fn neutral_settings_are_identity() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000364-facade.jpg").crop(100, 100, 400, 300);
    let mut r = renderer(&gpu, &source);
    let neutral = chain(&[
        (NodeKind::Exposure, &[]),
        (NodeKind::Contrast, &[]),
        (NodeKind::Grain, &[("amount", 0.0.into())]),
        (
            NodeKind::Border,
            &[
                ("top", 0.0.into()),
                ("right", 0.0.into()),
                ("bottom", 0.0.into()),
                ("left", 0.0.into()),
            ],
        ),
    ]);
    let original = r.readback_output(&Graph::default(), None, Quality::Full);
    let out = r.readback_output(&neutral, neutral.last(), Quality::Full);
    assert_eq!(out, original);
}

#[test]
fn exposure_through_display_matches_srgb_reference() {
    let Some(gpu) = gpu() else { return };
    // Every 8-bit level in R, reversed in G, a coarser ramp in B.
    let (w, h) = (256u32, 2u32);
    let mut rgba = Vec::new();
    for _ in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[x as u8, 255 - x as u8, (x / 4 * 4) as u8, 255]);
        }
    }
    let source = SourceImage::from_rgba8("ramp", w, h, rgba.clone());
    let mut r = renderer(&gpu, &source);
    r.set_display_size(w, h);
    for ev in [-2.0f64, -1.0, -0.35, 0.0, 0.5, 1.0, 2.0] {
        let graph = chain(&[(NodeKind::Exposure, &[("ev", ev.into())])]);
        r.render(&graph, graph.last(), Quality::Full);
        let (_, _, out) = r.readback_display().unwrap();
        let gain = (ev as f32).exp2();
        let expected: Vec<u8> = rgba
            .chunks(4)
            .flat_map(|p| {
                let e = |v: u8| maths::linear_to_srgb8(maths::srgb8_to_linear(v) * gain);
                [e(p[0]), e(p[1]), e(p[2]), 255]
            })
            .collect();
        // sRGB → Rec.2020 → half floats → sRGB: the matrix back to sRGB carries the half-float
        // rounding of a bright channel into a near-black one of a saturated colour, where the
        // sRGB curve is steepest. Up to 3 levels there at +2 EV; invisible, and the price of
        // half-float working textures.
        let diff = max_channel_diff(&out, &expected);
        assert!(diff <= 3, "ev {ev}: max channel difference {diff}");
    }
}

/// The split compare: left of the divider the photo before its edit (framed as after it),
/// right of it the edit.
#[test]
fn split_compare_shows_before_and_after() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000364-facade.jpg").crop(0, 0, 400, 300);
    let mut r = renderer(&gpu, &source);
    r.set_display_size(200, 150);
    // Cropped (geometry: both halves keep it), then brighter (the edit).
    let g = chain(&[
        (NodeKind::Crop, &[("aspect", "1:1".into())]),
        (NodeKind::Exposure, &[("ev", 1.0.into())]),
    ]);
    let shown = |r: &mut Renderer, g: &Graph| {
        r.render(g, g.last(), Quality::Full);
        r.readback_display().unwrap().2
    };
    let after = shown(&mut r, &g);
    let before = shown(&mut r, &g.geometry_only());
    r.set_compare(Some((std::sync::Arc::new(g.geometry_only()), 100.0)));
    let split = shown(&mut r, &g);
    for y in 0..150usize {
        for x in [0usize, 60, 99, 100, 150, 199] {
            let i = (y * 200 + x) * 4;
            let want = if x < 100 { &before } else { &after };
            assert_eq!(&split[i..i + 4], &want[i..i + 4], "({x}, {y})");
        }
    }
    assert_ne!(before, after);
    r.set_compare(None);
    assert_eq!(shown(&mut r, &g), after);
}

/// Mix: a node's result over its input in linear light; 0 gives the input exactly, 100 the
/// node's result exactly.
#[test]
fn mix_blends_a_node_with_its_input() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000364-facade.jpg").crop(100, 100, 200, 150);
    let mut r = renderer(&gpu, &source);
    let original = r.readback_output(&Graph::default(), None, Quality::Full);
    let at = |mix: f64| {
        chain(&[(
            NodeKind::Exposure,
            &[("ev", 1.0.into()), ("mix", mix.into())],
        )])
    };
    let full = r.readback_output(&at(100.0), at(100.0).last(), Quality::Full);
    let plain = chain(&[(NodeKind::Exposure, &[("ev", 1.0.into())])]);
    assert_eq!(full, r.readback_output(&plain, plain.last(), Quality::Full));
    assert_eq!(
        r.readback_output(&at(0.0), at(0.0).last(), Quality::Full),
        original
    );
    let half = r.readback_output(&at(50.0), at(50.0).last(), Quality::Full);
    let (worst, over) = compare(&half, &maths::mix_over(&original, full.clone(), 0.5), 2e-3);
    assert_eq!(over, 0.0, "worst {worst}");
    // Halfway in linear light: 1.5 times the input (it doubles at +1 EV).
    let p = (original.pixel(50, 50), half.pixel(50, 50));
    assert!(
        (p.1[1] - 1.5 * p.0[1]).abs() < 2e-3 * p.0[1].max(1.0),
        "{p:?}"
    );
}

/// The eyedropper's sample: the average of a node's output about a point, at full resolution.
#[test]
fn samples_average_a_nodes_output_about_a_point() {
    let Some(gpu) = gpu() else { return };
    // Left half sRGB 64, right half 192.
    let mut rgba = Vec::new();
    for _ in 0..40 {
        for x in 0..80 {
            let v = if x < 40 { 64 } else { 192 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let source = SourceImage::from_rgba8("halves", 80, 40, rgba);
    let mut r = renderer(&gpu, &source);
    let (dark, light) = (maths::srgb8_to_linear(64), maths::srgb8_to_linear(192));
    let photo = r.sample(&Graph::default(), None, (0.2, 0.5), 2).unwrap();
    assert!((photo[0] - dark).abs() < 1e-3, "{photo:?}");
    // Through a node (+1 EV), on the light side.
    let g = chain(&[(NodeKind::Exposure, &[("ev", 1.0.into())])]);
    let lit = r.sample(&g, g.last(), (0.8, 0.5), 2).unwrap();
    assert!((lit[1] - 2.0 * light).abs() < 2e-2, "{lit:?}");
    // On the edge between them: the average.
    let edge = r.sample(&Graph::default(), None, (0.5, 0.5), 1).unwrap();
    assert!(edge[0] > dark + 0.01 && edge[0] < light - 0.01, "{edge:?}");
}

/// The clipping warning paints the viewer only where the screen shows pure white (red) or
/// black (blue), only while it is on; the histogram counts the same pixels.
#[test]
fn clipping_warning_paints_only_clipped_pixels() {
    let Some(gpu) = gpu() else { return };
    // White, black, mid grey and near-white columns, two rows.
    let row: Vec<u8> = [255u8, 0, 128, 250]
        .iter()
        .flat_map(|v| [*v, *v, *v, 255])
        .collect();
    let source = SourceImage::from_rgba8("clip", 4, 2, row.repeat(2));
    let mut r = renderer(&gpu, &source);
    r.set_display_size(4, 2);
    let graph = Graph::default();
    let shown = |r: &mut Renderer, high: bool, low: bool| {
        r.set_clip_warning(high, low);
        r.render(&graph, None, Quality::Full);
        r.readback_display().unwrap().2
    };
    let plain = shown(&mut r, false, false);
    let warned = shown(&mut r, true, true);
    let px = |v: &[u8], i: usize| [v[4 * i], v[4 * i + 1], v[4 * i + 2]];
    let [wr, wg, wb] = px(&warned, 0);
    assert!(
        wr > 200 && wg < 80 && wb < 80,
        "white: {:?}",
        px(&warned, 0)
    );
    let [br, bg, bb] = px(&warned, 1);
    assert!(
        bb > 200 && br < 80 && bg < 120,
        "black: {:?}",
        px(&warned, 1)
    );
    assert_eq!(px(&warned, 2), px(&plain, 2), "mid grey untouched");
    assert_eq!(px(&warned, 3), px(&plain, 3), "near-white untouched");
    // Each half alone, and off again.
    let high = shown(&mut r, true, false);
    assert_eq!(
        (px(&high, 0), px(&high, 1)),
        (px(&warned, 0), px(&plain, 1))
    );
    let low = shown(&mut r, false, true);
    assert_eq!((px(&low, 0), px(&low, 1)), (px(&plain, 0), px(&warned, 1)));
    assert_eq!(shown(&mut r, false, false), plain);
    // The histogram's counts: one white and one black pixel a row.
    let counts = r.take_view_histogram(true).unwrap();
    assert_eq!((counts.highlights, counts.shadows), (2, 2));
    for bins in &counts.channels {
        assert_eq!(bins.len(), graft_render::HISTOGRAM_BINS);
        assert_eq!(bins.iter().sum::<u32>(), 8);
    }
}

/// The viewed image's histogram counts red, green and blue apart: the same for a grey, each
/// where its own value is for a colour.
#[test]
fn the_view_histogram_counts_each_channel() {
    let Some(gpu) = gpu() else { return };
    // Three greys and an orange.
    let row: Vec<u8> = [[40u8; 3], [128; 3], [200; 3], [230, 120, 30]]
        .iter()
        .flat_map(|c| [c[0], c[1], c[2], 255])
        .collect();
    let source = SourceImage::from_rgba8("channels", 4, 2, row.repeat(2));
    let mut r = renderer(&gpu, &source);
    r.set_display_size(4, 2);
    r.render(&Graph::default(), None, Quality::Full);
    let [red, green, blue] = r.take_view_histogram(true).unwrap().channels;
    let bin = |v: f64| ((v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 64.0) as usize).min(63);
    let linear = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    // sRGB to the working space (Rec.2020), a row a channel.
    let rows = [
        [0.627404, 0.329283, 0.043313],
        [0.069097, 0.91954, 0.011362],
        [0.016391, 0.088013, 0.895595],
    ];
    let orange = [230, 120, 30].map(linear);
    let mut places = Vec::new();
    for (counted, row) in [&red, &green, &blue].into_iter().zip(rows) {
        let mut expected = vec![0u32; graft_render::HISTOGRAM_BINS];
        for grey in [40, 128, 200] {
            expected[bin(linear(grey))] += 2;
        }
        let v: f64 = row.iter().zip(orange).map(|(m, v)| m * v).sum();
        expected[bin(v)] += 2;
        places.push(bin(v));
        assert_eq!(counted, &expected);
    }
    assert!(places[0] > places[1] && places[1] > places[2], "{places:?}");
}

/// A white Border round the photo is no clipped highlight: not in the histogram, not in the
/// warning, not with Alt held.
#[test]
fn the_frame_is_never_clipped() {
    let Some(gpu) = gpu() else { return };
    // Mid grey, a white pixel in it.
    let mut pixels = vec![128u8; 64 * 64 * 4];
    pixels[(32 * 64 + 32) * 4..][..3].fill(255);
    let source = SourceImage::from_rgba8("framed", 64, 64, pixels);
    let mut r = renderer(&gpu, &source);
    let graph = chain(&[(NodeKind::Border, &[])]);
    let (w, h) = graph.output_size(graph.last(), (64, 64));
    assert!(w > 64 && h > 64, "a border: {w} × {h}");
    r.set_display_size(w, h);
    let mut shown = |clip: [bool; 2], end: Option<Clipped>| {
        r.set_clip_warning(clip[0], clip[1]);
        r.set_clipped_only(end);
        r.render(&graph, graph.last(), Quality::Full);
        let out = r.readback_display().unwrap().2;
        (out, r.take_view_histogram(true).unwrap())
    };
    let (plain, counts) = shown([false; 2], None);
    assert_eq!(plain[..3], [255; 3], "the frame is white");
    assert_eq!((counts.highlights, counts.shadows), (1, 0));
    for bins in &counts.channels {
        assert_eq!(bins.iter().sum::<u32>(), 64 * 64, "the photo's pixels");
    }
    let (warned, _) = shown([true; 2], None);
    let changed = |a: &[u8], b: &[u8]| {
        let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        a.iter().zip(b).filter(|(a, b)| a != b).count()
    };
    assert_eq!(changed(&plain, &warned), 1);
    let (high, _) = shown([false; 2], Some(Clipped::Highlights));
    let lit = high.as_chunks::<4>().0.iter().filter(|p| p[0] == 255);
    assert_eq!(lit.count(), 1);
}

/// Setting a white or black point with Alt held: only the clipped pixels show, each channel on
/// its own, the image back afterwards; a small render (the presets' pictures) never has it.
#[test]
fn only_the_clipped_pixels_show() {
    let Some(gpu) = gpu() else { return };
    // White, black, mid grey, and a red whose other channels are at the bottom.
    let row: Vec<u8> = [[255u8; 3], [0; 3], [128; 3], [255, 0, 0]]
        .iter()
        .flat_map(|c| [c[0], c[1], c[2], 255])
        .collect();
    let source = SourceImage::from_rgba8("only", 4, 2, row.repeat(2));
    let mut r = renderer(&gpu, &source);
    r.set_display_size(4, 2);
    let graph = Graph::default();
    let shown = |r: &mut Renderer, end: Option<Clipped>| {
        r.set_clipped_only(end);
        r.render(&graph, None, Quality::Full);
        r.readback_display().unwrap().2
    };
    let px = |v: &[u8], i: usize| [v[4 * i], v[4 * i + 1], v[4 * i + 2]];
    let plain = shown(&mut r, None);
    let high = shown(&mut r, Some(Clipped::Highlights));
    assert_eq!([0, 1, 2].map(|i| px(&high, i)), [[255; 3], [0; 3], [0; 3]]);
    let low = shown(&mut r, Some(Clipped::Shadows));
    assert_eq!([0, 1, 2].map(|i| px(&low, i)), [[255; 3], [0; 3], [255; 3]]);
    // Lit exactly where the clipping warning paints: something shows only if a channel is up
    // at the top (red in sRGB is not, in the wider working space), black only if all are down.
    assert_ne!(px(&low, 3), [0; 3]);
    let small = r.render_small(&graph, None, 4).unwrap().2;
    r.set_clipped_only(None);
    assert_eq!(r.render_small(&graph, None, 4).unwrap().2, small);
    assert_eq!(shown(&mut r, None), plain);
}

/// The crop tool's picture (`Graph::crop_view`): inside the crop's frame it is the edit itself,
/// the masks below the crop in the same place on the photo.
#[test]
fn crop_view_is_the_edit_inside_the_frame() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (240u32, 160u32);
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            px.extend([60 + (x / 2) as u8, 60 + (y / 2) as u8, 110, 255]);
        }
    }
    let source = SourceImage::from_rgba8("ramp", w, h, px);
    // A frame of whole pixels, off the middle: 120 × 80 of 240 × 160.
    let crop = Params::with(&[
        ("zoom", 200.0.into()),
        ("x", 50.0.into()),
        ("y", (-50.0).into()),
    ]);
    let mut doc = Document::new(chain(&[
        (NodeKind::Crop, &[]),
        (NodeKind::Exposure, &[("ev", 1.0.into())]),
        (NodeKind::WhiteBalance, &[("temperature", 60.0.into())]),
        (NodeKind::Contrast, &[("contrast", (-60.0).into())]),
        (NodeKind::Exposure, &[("ev", (-1.0).into())]),
        (NodeKind::Border, &[]),
    ]));
    for (k, v) in crop.iter() {
        doc.apply(Command::SetParam {
            id: NodeId(1),
            key: k.into(),
            value: v.clone(),
        })
        .unwrap();
    }
    let mut mask = |node: u32, kind: NodeKind, set: &[(&str, f64)]| {
        let id = doc
            .apply(Command::AddMask {
                id: NodeId(node),
                kind,
            })
            .unwrap()
            .unwrap();
        for (k, v) in set {
            doc.apply(Command::SetParam {
                id,
                key: k.to_string(),
                value: (*v).into(),
            })
            .unwrap();
        }
        id
    };
    mask(
        2,
        NodeKind::RadialMask,
        &[("x", 30.0), ("y", 60.0), ("width", 50.0)],
    );
    mask(
        3,
        NodeKind::LinearMask,
        &[("angle", 30.0), ("position", 35.0)],
    );
    let bezier = mask(4, NodeKind::BezierMask, &[]);
    let paint = mask(5, NodeKind::PaintMask, &[]);
    let corner = |x: f32, y: f32| graft_core::BezierPoint {
        at: [x, y],
        before: [-0.1, 0.0],
        after: [0.1, 0.0],
    };
    doc.apply(Command::SetShape {
        id: bezier,
        shape: graft_core::Shape::Bezier(vec![
            corner(0.5, 0.1),
            corner(0.9, 0.6),
            corner(0.4, 0.8),
        ]),
    })
    .unwrap();
    doc.apply(Command::SetShape {
        id: paint,
        shape: graft_core::Shape::Paint(vec![graft_core::Stroke {
            points: vec![[0.1, 0.2], [0.7, 0.9]],
            radius: 0.1,
            hardness: 0.5,
            opacity: 1.0,
            erase: false,
        }]),
    })
    .unwrap();

    let graph = doc.graph().as_ref().clone();
    let whole = Params::with(&[
        ("aspect", "custom".into()),
        ("ratio", 1.5.into()),
        ("constrain", false.into()),
    ])
    .complete(NodeKind::Crop)
    .unwrap();
    let (shown, view) = graph.crop_view(NodeId(1), graph.last(), whole, (w, h));
    let mut r = renderer(&gpu, &source);
    // The edit without its border: what is inside the frame.
    let edit = r.readback_output(&graph, Some(NodeId(5)), Quality::Full);
    let seen = r.readback_output(&shown, Some(view), Quality::Full);
    let (ew, eh) = (edit.width, edit.height);
    assert_eq!(((ew, eh), (seen.width, seen.height)), ((120, 80), (w, h)));
    let g = graft_core::crop_geometry(&graph.node(NodeId(1)).unwrap().params, (w, h));
    let (x0, y0) = (
        (w as f64 / 2.0 + g.offset.0 - ew as f64 / 2.0).round() as u32,
        (h as f64 / 2.0 + g.offset.1 - eh as f64 / 2.0).round() as u32,
    );
    assert_ne!((x0, y0), (60, 40), "the frame is off the middle");
    let mut worst = 0f32;
    for y in 0..eh {
        for x in 0..ew {
            let a = &edit.rgba[((y * ew + x) * 4) as usize..][..3];
            let b = &seen.rgba[(((y + y0) * w + x + x0) * 4) as usize..][..3];
            for c in 0..3 {
                worst = worst.max((a[c] - b[c]).abs());
            }
        }
    }
    assert!(worst < 0.01, "{worst}");
    // The masks did something there.
    let bare = r.readback_output(&shown, Some(NodeId(1)), Quality::Full);
    assert_ne!(seen.rgba, bare.rgba);
}

/// A settled render's histogram is its own picture's, even if an earlier render's was never read
/// (an edit that came while the proxy before it was still on the GPU).
#[test]
fn settled_histogram_is_never_an_earlier_renders() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (64u32, 48u32);
    let grey = [96u8, 96, 96, 255].repeat((w * h) as usize);
    let mut r = renderer(&gpu, &SourceImage::from_rgba8("grey", w, h, grey));
    r.set_display_size(w, h);
    let at = |ev: f64| chain(&[(NodeKind::Exposure, &[("ev", ev.into())])]);
    let (dark, bright) = (at(0.0), at(1.5));
    r.render(&dark, dark.last(), Quality::Full);
    let before = r.take_view_histogram(true).unwrap().channels;
    for unread in [Quality::Proxy, Quality::Full] {
        r.render(&dark, dark.last(), unread);
        r.render(&bright, bright.last(), Quality::Full);
        let bins = r.take_view_histogram(true).unwrap().channels;
        assert_ne!(bins, before, "{unread:?}");
    }
}

/// The selected mask over the viewer: the image tinted where the mask is, and nowhere else (not
/// in the image a render gives, nor in the histogram); through a Crop after its node, where the
/// crop puts it.
#[test]
fn mask_overlay_tints_the_viewer_only() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (160u32, 120u32);
    let grey = [128u8, 128, 128, 255].repeat((w * h) as usize);
    let source = SourceImage::from_rgba8("grey", w, h, grey);
    let mut doc = Document::new(chain(&[(NodeKind::Exposure, &[("ev", 0.5.into())])]));
    let mask = doc
        .apply(Command::AddMask {
            id: NodeId(1),
            kind: NodeKind::RadialMask,
        })
        .unwrap()
        .unwrap();
    let plain = doc.graph().as_ref().clone();
    // Twice as close, on the middle.
    doc.apply(Command::InsertNode {
        after: Some(NodeId(1)),
        kind: NodeKind::Crop,
        params: Params::with(&[("zoom", 200.0.into())]),
    })
    .unwrap();
    let cropped = doc.graph().as_ref().clone();

    let mut r = renderer(&gpu, &source);
    r.set_display_size(w, h);
    let shown = |r: &mut Renderer, g: &Graph, overlay: Option<NodeId>| {
        r.set_mask_overlay(overlay);
        r.render(g, g.last(), Quality::Full);
        let (dw, dh, px) = r.readback_display().unwrap();
        let bins = r.take_view_histogram(true).unwrap().channels;
        let output = r.readback_output(g, g.last(), Quality::Full);
        ((dw, dh, px), bins, output)
    };
    // The display's pixel nearest (u, v) (0..1 across it).
    let at = |(dw, dh, px): &(u32, u32, Vec<u8>), u: f32, v: f32| {
        let (x, y) = ((u * *dw as f32) as u32, (v * *dh as f32) as u32);
        let i = ((y.min(dh - 1) * dw + x.min(dw - 1)) * 4) as usize;
        [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
    };
    let (bare, bare_bins, bare_output) = shown(&mut r, &plain, None);
    let (tinted, tinted_bins, tinted_output) = shown(&mut r, &plain, Some(mask));
    // Orange over the middle (where the radial is), the grey still through it; a corner, out
    // of the mask, as it was.
    let ([r0, g0, b0], [r1, g1, b1]) = (at(&bare, 0.5, 0.5), at(&tinted, 0.5, 0.5));
    assert!(r0 == g0 && g0 == b0, "{:?}", [r0, g0, b0]);
    assert!(
        r1 > r0 + 20 && b1 < b0 - 20 && r1 > g1 && g1 > b1,
        "{:?}",
        [r1, g1, b1]
    );
    assert_eq!(at(&tinted, 0.01, 0.01), at(&bare, 0.01, 0.01));
    assert_eq!(tinted_bins, bare_bins, "never in the histogram");
    let (worst, over) = compare(&tinted_output, &bare_output, 0.0);
    assert!(over == 0.0, "never in a render: {worst}");
    // Through the Crop: what shows at (u, v) is the mask at the middle half's (u, v).
    let (close, _, _) = shown(&mut r, &cropped, Some(mask));
    for i in 0..=8 {
        let (u, v) = (0.05 + 0.1125 * i as f32, 0.5);
        let (seen, expected) = (
            at(&close, u, v),
            at(&tinted, 0.25 + u / 2.0, 0.25 + v / 2.0),
        );
        let off = (0..3).map(|c| (seen[c] - expected[c]).abs()).max().unwrap();
        assert!(off <= 4, "at {u}: {seen:?} vs {expected:?}");
    }
}

#[test]
fn display_downscale_averages_in_linear_light() {
    let Some(gpu) = gpu() else { return };
    // Black/white checkerboard: the area average is linear 0.5, i.e. sRGB 188, not 128.
    let (w, h) = (8u32, 8u32);
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let source = SourceImage::from_rgba8("checker", w, h, rgba);
    let mut r = renderer(&gpu, &source);
    // Through a node (view pyramid) and straight from the source (source pyramid).
    let graph = chain(&[(NodeKind::Exposure, &[])]);
    for display in [(1, 1), (2, 2), (4, 4)] {
        r.set_display_size(display.0, display.1);
        for view in [graph.last(), None] {
            r.render(&graph, view, Quality::Full);
            let (_, _, out) = r.readback_display().unwrap();
            for px in out.chunks(4) {
                assert!(
                    px[0].abs_diff(188) <= 1,
                    "{display:?} {view:?}: got {}",
                    px[0]
                );
            }
        }
    }
}

#[test]
fn resampling_preserves_flat_regions() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::from_rgba8("flat", 7, 5, [140, 140, 140, 255].repeat(35));
    let empty = Graph::default();
    // Non-integer downscale (area filter weights must normalise) ...
    let mut r = renderer(&gpu, &source);
    r.set_display_size(3, 2);
    r.render(&empty, None, Quality::Full);
    let (_, _, down) = r.readback_display().unwrap();
    // ... upscale at ingest (bilinear) and at display (bilinear).
    let mut r = Renderer::new(&gpu, &source, (29, 23));
    r.set_display_size(61, 47);
    r.render(&empty, None, Quality::Full);
    let (_, _, up) = r.readback_display().unwrap();
    for px in down.chunks(4).chain(up.chunks(4)) {
        assert!(px[0].abs_diff(140) <= 1 && px[3] == 255, "got {px:?}");
    }
}

#[test]
fn cache_reruns_only_what_changed() {
    let Some(gpu) = gpu() else { return };
    let mut r = renderer(&gpu, &test_card(128, 96));
    r.set_display_size(64, 48);
    let mut g = standard();
    let ids: Vec<NodeId> = g.chain_order().iter().map(|n| n.id).collect();
    let run = |r: &mut Renderer, g: &Graph, view: Option<NodeId>| {
        let info = r.render(g, view, Quality::Full);
        (info.nodes_run, info.cache_hits)
    };

    // Exposure at zero changes nothing: it is skipped (a Lightroom-style chain of untouched
    // tools costs nothing).
    assert_eq!(run(&mut r, &g, g.last()), (3, 0));
    g = with_param(&g, ids[0], "ev", 0.3.into());
    // Hits count the cached outputs taken (nothing above one of them runs or is looked at).
    assert_eq!(run(&mut r, &g, g.last()), (4, 0));
    assert_eq!(run(&mut r, &g, g.last()), (0, 1), "nothing changed");
    // Change Grain: Grain and Border re-run on Contrast's cached output.
    g = with_param(&g, ids[2], "amount", 60.0.into());
    assert_eq!(run(&mut r, &g, g.last()), (2, 1));
    // The eye on an upstream node is a pure cache hit.
    assert_eq!(run(&mut r, &g, Some(ids[1])), (0, 1));
    // Disabling Grain: Border's input changed, so only Border runs.
    g = with_enabled(&g, ids[2], false);
    assert_eq!(run(&mut r, &g, g.last()), (1, 1));
    // Re-enabling is instant: both versions are cached.
    g = with_enabled(&g, ids[2], true);
    assert_eq!(run(&mut r, &g, g.last()), (0, 1));
    // A proxy is a different resolution: everything runs once, then it's cached too.
    assert_eq!(r.render(&g, g.last(), Quality::Proxy).nodes_run, 4);
    assert_eq!(r.render(&g, g.last(), Quality::Proxy).nodes_run, 0);
    assert_eq!(run(&mut r, &g, g.last()), (0, 1), "full results survived");

    // A tiny budget evicts everything not on the current path.
    r.set_cache_budget(1);
    r.render(&g, g.last(), Quality::Full);
    let path_bytes = r.cache_bytes();
    assert_eq!(run(&mut r, &g, Some(ids[0])), (0, 1));
    assert!(r.cache_bytes() < path_bytes, "evicted off-path entries");
}

#[test]
fn disabled_node_is_bypassed() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000380-southbank.jpg").crop(200, 300, 300, 200);
    let mut r = renderer(&gpu, &source);
    let g = standard();
    let contrast = g.chain_order()[1].id;
    let without = chain(&[
        (NodeKind::Exposure, &[]),
        (NodeKind::Grain, &[("amount", 15.0.into())]),
        (NodeKind::Border, &[]),
    ]);
    let disabled = with_enabled(&g, contrast, false);
    let a = r.readback_output(&disabled, disabled.last(), Quality::Full);
    // Same node ids matter for the grain seed: rebuild `without` with the original ids.
    let b_graph = Graph::from_nodes(
        disabled
            .nodes()
            .iter()
            .filter(|n| n.id != contrast)
            .map(|n| {
                let mut n = n.clone();
                if n.input == Some(contrast) {
                    n.input = disabled.node(contrast).unwrap().input;
                }
                n
            })
            .collect(),
    )
    .unwrap();
    let b = r.readback_output(&b_graph, b_graph.last(), Quality::Full);
    assert_eq!(a, b);
    assert_ne!(
        r.readback_output(&without, without.last(), Quality::Full),
        r.readback_output(&g, g.last(), Quality::Full)
    );
}

#[test]
fn border_geometry_and_colour() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::from_rgba8("flat", 100, 50, [128, 128, 128, 255].repeat(5000));
    let mut r = renderer(&gpu, &source);
    let grey = maths::srgb8_to_linear(128);
    // (sides % left, top, right, bottom; measure; colour; output size; photo's top-left).
    for (sides, measure, colour, size, (bx, by)) in [
        ([4.0; 4], "short", "white", (104, 54), (2, 2)), // 4 % of the 50 px short edge
        ([4.0; 4], "each", "black", (108, 54), (4, 2)),  // 4 % of each dimension
        ([2.0, 4.0, 6.0, 20.0], "short", "white", (104, 62), (1, 2)), // per side
    ] {
        let g = chain(&[(
            NodeKind::Border,
            &[
                ("left", sides[0].into()),
                ("top", sides[1].into()),
                ("right", sides[2].into()),
                ("bottom", sides[3].into()),
                ("measure", measure.into()),
                ("colour", colour.into()),
            ],
        )]);
        let out = r.readback_output(&g, g.last(), Quality::Full);
        assert_eq!((out.width, out.height), size, "{sides:?} {measure}");
        let fill = if colour == "white" { 1.0 } else { 0.0 };
        for y in 0..out.height {
            for x in 0..out.width {
                let inside = x >= bx && x < bx + 100 && y >= by && y < by + 50;
                let want = if inside { grey } else { fill };
                let px = out.pixel(x, y);
                assert!(
                    (px[0] - want).abs() < 1e-3,
                    "({x},{y}) = {px:?}, want {want}"
                );
            }
        }
    }
}

#[test]
fn grain_strength_and_seed() {
    let Some(gpu) = gpu() else { return };
    // Middle grey, where grain is strongest; std of the log2 ratio is the grain in stops.
    let grey = maths::linear_to_srgb8(0.18);
    let source = SourceImage::from_rgba8("grey", 400, 400, [grey, grey, grey, 255].repeat(160_000));
    let mut r = Renderer::new(&gpu, &source, (2000, 2000));
    let base = r.readback_output(&Graph::default(), None, Quality::Full);
    let stops = |out: &LinearImage| {
        let v: Vec<f32> = out
            .rgba
            .chunks(4)
            .zip(base.rgba.chunks(4))
            .map(|(a, b)| (a[1] / b[1]).log2())
            .collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32;
        (mean, var.sqrt())
    };
    let grain = |amount: f64| chain(&[(NodeKind::Grain, &[("amount", amount.into())])]);
    let (m50, s50) = stops(&r.readback_output(&grain(50.0), Some(NodeId(1)), Quality::Full));
    let (_, s100) = stops(&r.readback_output(&grain(100.0), Some(NodeId(1)), Quality::Full));
    eprintln!("grain at grey: amount 50 = {s50:.3} stops (mean {m50:.4}), amount 100 = {s100:.3}");
    assert!(m50.abs() < 0.01, "grain shifts brightness: {m50} stops");
    // Amount 100 = 0.5 stops standard deviation at middle grey.
    assert!((s100 - 0.5).abs() < 0.08, "amount 100: {s100} stops");
    assert!(
        (s100 / s50 - 2.0).abs() < 0.1,
        "not proportional: {s50} vs {s100}"
    );
    // Deterministic across renderers...
    let g = grain(50.0);
    let first = r.readback_output(&g, Some(NodeId(1)), Quality::Full);
    let again = Renderer::new(&gpu, &source, (2000, 2000)).readback_output(
        &g,
        Some(NodeId(1)),
        Quality::Full,
    );
    assert!(first == again, "grain is not deterministic");
    // ...and seeded by node id: the same Grain as node 2 (after a neutral Exposure) differs.
    let as_node_2 = chain(&[
        (NodeKind::Exposure, &[]),
        (NodeKind::Grain, &[("amount", 50.0.into())]),
    ]);
    let other = r.readback_output(&as_node_2, Some(NodeId(2)), Quality::Full);
    assert!(first != other, "two Grain nodes share a seed");
}

#[test]
fn proxy_matches_full_at_viewer_size() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000462-stairwell.jpg");
    let mut r = renderer(&gpu, &source);
    // About a sixth of the photo, like the viewer at 1440 × 900.
    let display = (source.width / 6, source.height / 6);
    r.set_display_size(display.0, display.1);
    assert!(r.proxy_level() >= 2, "proxy level {}", r.proxy_level());
    let no_grain = chain(&[
        (
            NodeKind::Exposure,
            &[("ev", 0.4.into()), ("blacks", (-20.0).into())],
        ),
        (NodeKind::Contrast, &[("contrast", 35.0.into())]),
        (NodeKind::Border, &[]),
    ]);
    for (graph, mean_max, worst_max) in [(no_grain, 0.4, 16), (standard(), 0.5, 16)] {
        r.render(&graph, graph.last(), Quality::Full);
        let (_, _, full) = r.readback_display().unwrap();
        let info = r.render(&graph, graph.last(), Quality::Proxy);
        assert!(info.level >= 2 && info.nodes_run > 0);
        let (_, _, proxy) = r.readback_display().unwrap();
        let diffs: Vec<u8> = full
            .iter()
            .zip(&proxy)
            .map(|(a, b)| a.abs_diff(*b))
            .collect();
        let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
        let worst = *diffs.iter().max().unwrap();
        eprintln!(
            "proxy level {} vs full: mean {mean:.3}, worst {worst}",
            info.level
        );
        // Different filter footprints differ on sharp edges only; on average they agree.
        assert!(
            mean <= mean_max && worst <= worst_max,
            "proxy vs full: mean {mean:.2}, worst {worst}"
        );
    }
}

#[test]
fn golden_exposure_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg");
    let g = chain(&[(NodeKind::Exposure, &[("ev", 0.7.into())])]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "exposure_+0.7ev_stairwell.png",
    );
}

#[test]
fn golden_contrast_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let g = chain(&[(
        NodeKind::Contrast,
        &[
            ("contrast", 40.0.into()),
            ("shadows", 20.0.into()),
            ("highlights", (-30.0).into()),
        ],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "contrast_film_+40_spire.png",
    );
}

#[test]
fn golden_grain_spire_sky() {
    let Some(gpu) = gpu() else { return };
    // 1:1 crop of midtone sky so the grain itself is visible (no downscale).
    let photo = photo("R0000451-spire.jpg").crop(60, 60, 256, 256);
    let g = chain(&[(
        NodeKind::Grain,
        &[
            ("amount", 60.0.into()),
            ("size", 40.0.into()),
            ("roughness", 50.0.into()),
        ],
    )]);
    golden(&gpu, &photo, &g, (256, 256), "grain_60_spire_sky_1to1.png");
}

#[test]
fn golden_border_stairwell() {
    let Some(gpu) = gpu() else { return };
    // The reference photos have white borders baked in; crop them away first.
    let original = photo("R0000462-stairwell.jpg");
    let photo = original.trim_frame(24, 2);
    assert!(
        photo.width < original.width && photo.height < original.height,
        "no baked frame found"
    );
    // Saved by Border version 1 (one width, per dimension): upgraded, the same image.
    let g = saved_v1(
        NodeKind::Border,
        &[
            ("width", 4.0.into()),
            ("colour", "black".into()),
            ("even", false.into()),
        ],
    );
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 256.0 / out.1 as f64).round() as u32, 256);
    golden(&gpu, &photo, &g, display, "border_black_4pc_stairwell.png");
}

#[test]
fn golden_border_instant_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg").trim_frame(24, 2);
    // The Instant preset: a warm white paper, deeper at the bottom.
    let (g, _) = presets::build("instant", None, 1).unwrap();
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 256.0 / out.1 as f64).round() as u32, 256);
    golden(&gpu, &photo, &g, display, "border_instant_stairwell.png");
}

#[test]
fn golden_preset_caption_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg").trim_frame(24, 2);
    // The Caption preset: the photo's name and day in the white band under it.
    let (g, _) = presets::build("caption", None, 1).unwrap();
    let g = g
        .for_photo(&graft_core::PhotoFacts {
            filename: "R0000380".into(),
            date: "2026-03-14".into(),
            raw: false,
        })
        .into_owned();
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 480.0 / out.1 as f64).round() as u32, 480);
    golden(&gpu, &photo, &g, display, "preset_caption_southbank.png");
}

#[test]
fn golden_border_gallery_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg").trim_frame(24, 2);
    // The Gallery preset: more at the bottom (its sides follow the preset).
    let mut g = chain(&[(NodeKind::Border, &[])]);
    let id = g.last().unwrap();
    g = with_param(&g, id, "preset", "gallery".into());
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 256.0 / out.1 as f64).round() as u32, 256);
    golden(&gpu, &photo, &g, display, "border_gallery_stairwell.png");
}

/// A one-node graph as a build of the node's version 1 saved it (loading upgrades it).
fn saved_v1(kind: NodeKind, params: &[(&str, Value)]) -> Graph {
    Graph::from_nodes(vec![graft_core::Node {
        id: NodeId(1),
        kind,
        version: 1,
        enabled: true,
        input: None,
        masks: Vec::new(),
        second: None,
        branch: false,
        params: Params::with(params),
        shape: None,
        name: None,
        preset: None,
    }])
    .unwrap()
}

#[test]
fn golden_standard_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg");
    let g = standard();
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 320.0 / out.1 as f64).round() as u32, 320);
    golden(&gpu, &photo, &g, display, "standard_southbank.png");
}

// ── helpers ──────────────────────────────────────────────────────────────────────────────

fn with_param(g: &Graph, id: NodeId, key: &str, value: Value) -> Graph {
    let nodes = g
        .nodes()
        .iter()
        .map(|n| {
            let mut n = n.clone();
            if n.id == id {
                let mut values: Vec<(&str, Value)> = n
                    .params
                    .iter()
                    .filter(|(k, _)| *k != key)
                    .map(|(k, v)| (k, v.clone()))
                    .collect();
                values.push((key, value.clone()));
                n.params = params(n.kind, &values);
            }
            n
        })
        .collect();
    Graph::from_nodes(nodes).unwrap()
}

fn with_enabled(g: &Graph, id: NodeId, enabled: bool) -> Graph {
    let nodes = g
        .nodes()
        .iter()
        .map(|n| {
            let mut n = n.clone();
            if n.id == id {
                n.enabled = enabled;
            }
            n
        })
        .collect();
    Graph::from_nodes(nodes).unwrap()
}

fn fit_height(photo: &SourceImage, h: u32) -> (u32, u32) {
    (
        (photo.width as f64 * h as f64 / photo.height as f64).round() as u32,
        h,
    )
}

fn max_channel_diff(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn golden_white_balance_card() {
    let Some(gpu) = gpu() else { return };
    let g = chain(&[(
        NodeKind::WhiteBalance,
        &[("temperature", 50.0.into()), ("tint", (-20.0).into())],
    )]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "white_balance_card.png",
    );
}

#[test]
fn golden_vibrance_card() {
    let Some(gpu) = gpu() else { return };
    let g = chain(&[(
        NodeKind::Vibrance,
        &[("vibrance", 70.0.into()), ("saturation", (-30.0).into())],
    )]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "vibrance_card.png",
    );
}

#[test]
fn golden_colour_mixer_card() {
    let Some(gpu) = gpu() else { return };
    let g = chain(&[(
        NodeKind::ColourMixer,
        &[
            ("hue_blue", 60.0.into()),
            ("sat_green", (-100.0).into()),
            ("lum_red", 60.0.into()),
            ("lum_aqua", (-60.0).into()),
        ],
    )]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "colour_mixer_card.png",
    );
}

#[test]
fn golden_black_white_card() {
    let Some(gpu) = gpu() else { return };
    let g = chain(&[(
        NodeKind::BlackWhite,
        &[("red", 80.0.into()), ("blue", (-80.0).into())],
    )]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "black_white_card.png",
    );
}

#[test]
fn golden_colour_grading_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg");
    let g = chain(&[(
        NodeKind::ColourGrading,
        &[
            ("shadows_sat", 60.0.into()),
            ("highlights_sat", 50.0.into()),
        ],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "colour_grading_split_stairwell.png",
    );
}

#[test]
fn golden_vignette_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg");
    let g = chain(&[(NodeKind::Vignette, &[("amount", (-60.0).into())])]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "vignette_-60_stairwell.png",
    );
}

#[test]
fn golden_sharpen_spire_1to1() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg").crop(600, 1250, 256, 256);
    let g = chain(&[(
        NodeKind::Sharpen,
        &[("amount", 120.0.into()), ("radius", 1.5.into())],
    )]);
    golden(&gpu, &photo, &g, (256, 256), "sharpen_120_spire_1to1.png");
}

#[test]
fn golden_burn_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let g = chain(&[(NodeKind::Burn, &[("amount", 60.0.into())])]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "burn_60_spire.png",
    );
}

#[test]
fn golden_masks_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg");
    let g = masked_chain();
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "masks_southbank.png",
    );
}

#[test]
fn golden_crop_straighten_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    // Saved by Crop version 1: upgraded, the same image.
    let g = saved_v1(
        NodeKind::Crop,
        &[
            ("angle", 5.0.into()),
            ("aspect", "4:5".into()),
            ("zoom", 120.0.into()),
        ],
    );
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 256.0 / out.1 as f64).round() as u32, 256);
    golden(&gpu, &photo, &g, display, "crop_5deg_4x5_spire.png");
}

#[test]
fn golden_label_caption_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg").trim_frame(24, 2);
    // A Polaroid-ish border with the caption in its band, left, with the photo's edge.
    let mut g = chain(&[
        (NodeKind::Border, &[]),
        (
            NodeKind::Label,
            &[
                ("text", "Southbank, London".into()),
                ("colour", "dark".into()),
                ("size", 4.0.into()),
                ("anchor", "bottom_left".into()),
                ("in_border", true.into()),
            ],
        ),
    ]);
    let border = g.chain_order()[0].id;
    g = with_param(&g, border, "preset", "polaroid".into());
    let out = g.output_size(g.last(), (photo.width, photo.height));
    let display = ((out.0 as f64 * 320.0 / out.1 as f64).round() as u32, 320);
    golden(&gpu, &photo, &g, display, "label_caption_southbank.png");
}

/// Text is drawn at the image's own resolution: the full render's label is sharp, not the
/// proxy's scaled up, and both are where the anchor says.
#[test]
fn labels_draw_at_each_resolution() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::from_rgba8("grey", 800, 600, [40, 40, 40, 255].repeat(480_000));
    let mut r = Renderer::new(&gpu, &source, (3200, 2400));
    let g = chain(&[(
        NodeKind::Label,
        &[("text", "Graft".into()), ("size", 10.0.into())],
    )]);
    for quality in [Quality::Full, Quality::Proxy] {
        let out = r.readback_output(&g, g.last(), quality);
        let lit: Vec<(u32, u32)> = (0..out.height)
            .flat_map(|y| (0..out.width).map(move |x| (x, y)))
            .filter(|(x, y)| out.pixel(*x, *y)[0] > 0.5)
            .collect();
        assert!(!lit.is_empty(), "{quality:?}: no text");
        // Bottom right, inside the 3 % margin.
        let (w, h) = (out.width as f32, out.height as f32);
        assert!(
            lit.iter()
                .all(|(x, y)| (*x as f32) > w * 0.5 && (*y as f32) > h * 0.7)
        );
        assert!(
            lit.iter()
                .all(|(x, y)| (*x as f32) < w * 0.975 && (*y as f32) < h * 0.975)
        );
    }
}

#[test]
fn golden_transform_keystone_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    // The spire's verticals, made to lean in (the top narrower), a little turned: black past it.
    let g = chain(&[(
        NodeKind::Transform,
        &[("vertical", (-35.0).into()), ("rotate", 2.0.into())],
    )]);
    let display = (
        (photo.width as f64 * 256.0 / photo.height as f64).round() as u32,
        256,
    );
    golden(&gpu, &photo, &g, display, "transform_keystone_spire.png");
}

#[test]
fn golden_crop_free_corners_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    // Turned 8°, Auto-crop off: the turned photo's corners, empty (black), at a free aspect.
    let g = chain(&[(
        NodeKind::Crop,
        &[
            ("angle", 8.0.into()),
            ("constrain", false.into()),
            ("aspect", "custom".into()),
            ("ratio", 1.0.into()),
        ],
    )]);
    let out = g.output_size(g.last(), (photo.width, photo.height));
    assert_eq!(out.0, out.1, "square");
    golden(&gpu, &photo, &g, (256, 256), "crop_free_corners_spire.png");
}

#[test]
fn golden_clarity_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg");
    let g = chain(&[(
        NodeKind::Clarity,
        &[("clarity", 70.0.into()), ("texture", 40.0.into())],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "clarity_70_texture_40_stairwell.png",
    );
}

#[test]
fn golden_reformat_instagram_pad_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg");
    // The portrait photo in Instagram's landscape format: padded black, a little left.
    let g = chain(&[(
        NodeKind::Reformat,
        &[
            ("preset", "instagram_landscape".into()),
            ("fit", "pad".into()),
            ("colour", "black".into()),
            ("x", (-40.0).into()),
        ],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        (382, 200),
        "reformat_instagram_pad_southbank.png",
    );
}

/// The Tone Curve's histogram: its input's brightness, counted on the GPU from the cache.
#[test]
fn histogram_of_the_curves_input() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(256, 64);
    let g = chain(&[
        (NodeKind::Exposure, &[("ev", 0.5.into())]),
        (NodeKind::ToneCurve, &[]),
    ]);
    let curve = g.last().unwrap();
    let mut r = renderer(&gpu, &source);
    r.set_display_size(256, 64);
    assert!(r.input_histogram(&g, curve).is_none(), "nothing cached yet");
    r.render(&g, Some(curve), Quality::Full);
    let bins = r.input_histogram(&g, curve).expect("counted");
    assert_eq!(bins.len(), graft_render::HISTOGRAM_BINS);
    assert_eq!(bins.iter().sum::<u32>(), 256 * 64);
    assert!(
        r.input_histogram(&g, curve).is_none(),
        "unchanged: not counted again"
    );
    // The same counts on the CPU, from the Exposure's output (bin edges may round apart).
    let exposure = g.chain_order()[0].id;
    let input = r.readback_output(&g, Some(exposure), Quality::Full);
    let mut cpu = vec![0u32; 64];
    for px in input.rgba.chunks(4) {
        let l = maths::luma([px[0], px[1], px[2]])
            .clamp(0.0, 1.0)
            .powf(1.0 / 2.2);
        cpu[((l * 64.0) as usize).min(63)] += 1;
    }
    let apart: u32 = bins.iter().zip(&cpu).map(|(a, b)| a.abs_diff(*b)).sum();
    assert!(apart <= 256 * 64 / 100, "{apart} counts apart");
}

/// What Export renders: the chain's end at full resolution, at the format's exact size.
#[test]
fn export_render_is_the_formats_size() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let g = chain(&[
        (
            NodeKind::Crop,
            &[("angle", 3.0.into()), ("aspect", "3:2".into())],
        ),
        (NodeKind::Clarity, &[("clarity", 40.0.into())]),
        (NodeKind::Grade, &[("gain", 1.1.into())]),
        (NodeKind::Reformat, &[("preset", "instagram_square".into())]),
        (
            NodeKind::Border,
            &[
                ("top", 2.0.into()),
                ("right", 2.0.into()),
                ("bottom", 6.0.into()),
                ("left", 2.0.into()),
            ],
        ),
    ]);
    let mut r = renderer(&gpu, &photo);
    let (w, h, rgba) = r.render_linear(&g, g.last());
    let [l, t, rt, b] = graft_core::border_widths(&g.chain_order()[4].params, (1080, 1080));
    assert_eq!((w, h), (1080 + l + rt, 1080 + t + b));
    assert_eq!(rgba.len(), (w * h * 4) as usize);
    // The same pixels as the viewer's full-quality render of that node.
    let full = r.readback_output(&g, g.last(), Quality::Full);
    assert_eq!((full.width, full.height), (w, h));
    let worst = rgba
        .iter()
        .zip(&full.rgba)
        .map(|(a, b)| (a.to_f32() - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "export and viewer differ by {worst}");
}

/// The eye on the bottom of a mask tree (radial dilated and blurred, minus a much-blurred
/// Bézier), at the photo's full size, so the big blur runs on reduced levels.
#[test]
fn golden_mask_tree_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let g = mask_tree_chain();
    let root = g.mask_of(NodeId(1)).unwrap().id;
    let mut r = renderer(&gpu, &photo);
    let size = fit_height(&photo, 256);
    r.set_display_size(size.0, size.1);
    r.render(&g, Some(root), Quality::Full);
    let (w, h, pixels) = r.readback_display().unwrap();
    golden_pixels(w, h, &pixels, "mask_tree_view_spire.png");
}

/// A main column (Exposure, Vibrance, Contrast) with a branch from Exposure (Black & White, a
/// Crop that makes it smaller, a Grain turned off) merged back by a Blend at 40%, then a
/// Vignette on the merged image.
fn branched_chain() -> Graph {
    joined_chain(None)
}

/// `branched_chain` with a Switch in the Blend's place, showing `show` ("column" or "branch").
fn switched_chain(show: &str) -> Graph {
    joined_chain(Some(show))
}

fn joined_chain(switch: Option<&str>) -> Graph {
    let mut doc = Document::new(chain(&[
        (NodeKind::Exposure, &[("ev", 0.5.into())]),
        (NodeKind::Vibrance, &[("saturation", 60.0.into())]),
        (NodeKind::Contrast, &[("contrast", 30.0.into())]),
    ]));
    let add = |doc: &mut Document, command: Command| doc.apply(command).unwrap().unwrap();
    let bw = add(
        &mut doc,
        Command::StartBranch {
            from: Some(NodeId(1)),
            kind: NodeKind::BlackWhite,
            params: Params::with(&[("red", (-40.0).into())]),
        },
    );
    let crop = add(
        &mut doc,
        Command::InsertNode {
            after: Some(bw),
            kind: NodeKind::Crop,
            params: Params::with(&[("zoom", 150.0.into()), ("x", 30.0.into())]),
        },
    );
    let grain = add(
        &mut doc,
        Command::InsertNode {
            after: Some(crop),
            kind: NodeKind::Grain,
            params: Params::default(),
        },
    );
    doc.apply(Command::SetEnabled {
        id: grain,
        enabled: false,
    })
    .unwrap();
    let (after, second) = (NodeId(3), grain);
    let (join, key, value) = match switch {
        Some(show) => (
            add(&mut doc, Command::AddSwitch { after, second }),
            "input",
            Value::from(show),
        ),
        None => (
            add(&mut doc, Command::AddBlend { after, second }),
            "mix",
            40.0.into(),
        ),
    };
    doc.apply(Command::SetParam {
        id: join,
        key: key.into(),
        value,
    })
    .unwrap();
    add(
        &mut doc,
        Command::InsertNode {
            after: Some(join),
            kind: NodeKind::Vignette,
            params: Params::with(&[("amount", (-40.0).into())]),
        },
    );
    doc.graph().as_ref().clone()
}

#[test]
fn branches_match_cpu_reference() {
    let Some(gpu) = gpu() else { return };
    let g = branched_chain();
    assert_eq!(g.nodes().len(), 8);
    let sources = [
        test_card(256, 64),
        photo("R0000451-spire.jpg").crop(600, 700, 320, 240),
    ];
    for source in &sources {
        let mut r = renderer(&gpu, source);
        let linear = r.readback_output(&Graph::default(), None, Quality::Full);
        // Every node: both columns, the Blend and after it.
        for node in g.nodes() {
            let (worst, over) = compare(
                &r.readback_output(&g, Some(node.id), Quality::Full),
                &maths::render_cpu_with(&g, Some(node.id), &linear, None),
                1e-2,
            );
            assert!(
                over <= 1e-3,
                "{}: node {} {:?} worst {worst}, {:.4}% over tolerance",
                source.name,
                node.id.0,
                node.kind,
                over * 100.0
            );
        }
    }
}

#[test]
fn switch_shows_one_side_whole() {
    let Some(gpu) = gpu() else { return };
    let sources = [
        test_card(256, 64),
        photo("R0000451-spire.jpg").crop(600, 700, 320, 240),
    ];
    for show in ["column", "branch"] {
        let g = switched_chain(show);
        let switch = g
            .nodes()
            .iter()
            .find(|n| n.kind == NodeKind::Switch)
            .unwrap();
        let (column, branch) = (switch.input.unwrap(), switch.second.unwrap());
        for source in &sources {
            let mut r = renderer(&gpu, source);
            let linear = r.readback_output(&Graph::default(), None, Quality::Full);
            // Every node as the CPU has it, the Switch and the Vignette after it included.
            for node in g.nodes() {
                let (worst, over) = compare(
                    &r.readback_output(&g, Some(node.id), Quality::Full),
                    &maths::render_cpu_with(&g, Some(node.id), &linear, None),
                    1e-2,
                );
                assert!(
                    over <= 1e-3,
                    "{show} {}: node {} {:?} worst {worst}, {:.4}% over tolerance",
                    source.name,
                    node.id.0,
                    node.kind,
                    over * 100.0
                );
            }
            // Only the side it shows, none of the other: this column's image as it is, or the
            // branch's (stretched over this column's size, as a Blend at 100% has it).
            let out = r.readback_output(&g, Some(switch.id), Quality::Full);
            let expected = if show == "column" {
                r.readback_output(&g, Some(column), Quality::Full)
            } else {
                let mut blend = joined_chain(None);
                let id = blend
                    .nodes()
                    .iter()
                    .find(|n| n.kind == NodeKind::Blend)
                    .unwrap()
                    .id;
                blend = with_param(&blend, id, "mix", 100.0.into());
                assert_eq!(blend.node(id).unwrap().second, Some(branch));
                r.readback_output(&blend, Some(id), Quality::Full)
            };
            let (worst, over) = compare(&out, &expected, 1e-4);
            assert!(over == 0.0, "{show} {}: worst {worst}", source.name);
        }
    }
}

#[test]
fn switching_sides_reuses_the_cache() {
    let Some(gpu) = gpu() else { return };
    let mut r = renderer(&gpu, &test_card(128, 96));
    r.set_display_size(64, 48);
    let mut g = switched_chain("branch");
    let end = g.last();
    let switch = g
        .nodes()
        .iter()
        .find(|n| n.kind == NodeKind::Switch)
        .unwrap()
        .id;
    let run = |r: &mut Renderer, g: &Graph| {
        let info = r.render(g, end, Quality::Full);
        (info.nodes_run, info.cache_hits)
    };
    // Exposure, Vibrance, Contrast; Black & White, Crop (Grain is off); Switch; Vignette.
    assert_eq!(run(&mut r, &g).0, 7);
    // To this column: the Switch lets it through as it is, so only the Vignette runs, on
    // Contrast's image from the cache (the branch isn't needed).
    g = with_param(&g, switch, "input", "column".into());
    assert_eq!(run(&mut r, &g), (1, 1));
    // Back to the branch: nothing runs; the image it had comes from the cache.
    g = with_param(&g, switch, "input", "branch".into());
    assert_eq!(run(&mut r, &g), (0, 1));
}

#[test]
fn branch_edits_rerun_only_their_side() {
    let Some(gpu) = gpu() else { return };
    let mut r = renderer(&gpu, &test_card(128, 96));
    r.set_display_size(64, 48);
    let mut g = branched_chain();
    let end = g.last();
    // Exposure, Vibrance, Contrast; Black & White, Crop (Grain is off); Blend; Vignette.
    assert_eq!(r.render(&g, end, Quality::Full).nodes_run, 7);
    // The branch's Black & White: it, the Crop, the Blend and the Vignette run again; the
    // main column comes from the cache.
    let bw = g.branches(Some(NodeId(1))).next().unwrap().id;
    g = with_param(&g, bw, "red", 20.0.into());
    let info = r.render(&g, end, Quality::Full);
    assert_eq!((info.nodes_run, info.cache_hits), (4, 2));
    // Mix only: the Blend and the Vignette, on both inputs from the cache.
    let blend = g
        .nodes()
        .iter()
        .find(|n| n.kind == NodeKind::Blend)
        .unwrap()
        .id;
    g = with_param(&g, blend, "mix", 70.0.into());
    let info = r.render(&g, end, Quality::Full);
    assert_eq!((info.nodes_run, info.cache_hits), (2, 2));
    // The Blend off: the Vignette on the main column alone.
    g = with_enabled(&g, blend, false);
    let info = r.render(&g, end, Quality::Full);
    assert_eq!((info.nodes_run, info.cache_hits), (1, 1));
    assert_eq!(info.output_size, (128, 96));
}

#[test]
fn golden_blend_branch_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    golden(
        &gpu,
        &photo,
        &branched_chain(),
        fit_height(&photo, 256),
        "blend_branch_spire.png",
    );
}

#[test]
fn golden_switch_branch_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    golden(
        &gpu,
        &photo,
        &switched_chain("branch"),
        fit_height(&photo, 256),
        "switch_branch_spire.png",
    );
}

#[test]
fn golden_grade_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    // Levels: the black point up, the white point down, a touch of gamma.
    let g = chain(&[(
        NodeKind::Grade,
        &[
            ("blackpoint", 0.03.into()),
            ("whitepoint", 0.7.into()),
            ("gamma", 0.8.into()),
        ],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "grade_levels_spire.png",
    );
}

#[test]
fn golden_colour_correct_card() {
    let Some(gpu) = gpu() else { return };
    let g = chain(&[(
        NodeKind::ColourCorrect,
        &[
            ("master_saturation", 1.5.into()),
            ("shadows_gain", 0.6.into()),
            ("midtones_contrast", 1.4.into()),
            ("highlights_saturation", 0.3.into()),
            ("highlights_offset", 0.05.into()),
        ],
    )]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "colour_correct_card.png",
    );
}

#[test]
fn golden_dehaze_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let g = chain(&[(NodeKind::Clarity, &[("dehaze", 60.0.into())])]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "dehaze_60_spire.png",
    );
}

#[test]
fn golden_noise_reduction_spire_1to1() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg").crop(600, 1250, 256, 256);
    let g = chain(&[(
        NodeKind::NoiseReduction,
        &[("luminance", 80.0.into()), ("detail", 40.0.into())],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        (256, 256),
        "noise_reduction_80_spire_1to1.png",
    );
}

#[test]
fn golden_tone_curve_southbank() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000380-southbank.jpg");
    let g = chain(&[(
        NodeKind::ToneCurve,
        &[(
            "points",
            Value::Points(vec![[0.0, 0.05], [0.3, 0.2], [0.7, 0.85], [1.0, 0.95]]),
        )],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "tone_curve_s_southbank.png",
    );
}

#[test]
fn golden_drawn_masks_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    golden(
        &gpu,
        &photo,
        &drawn_chain(),
        fit_height(&photo, 256),
        "drawn_masks_spire.png",
    );
}

#[test]
fn masks_change_the_cache_key() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(64, 48);
    let mut r = renderer(&gpu, &source);
    let g = masked_chain();
    let last = g.last();
    r.render(&g, last, Quality::Full);
    assert!(r.is_cached(&g, last));
    // Moving a mask re-renders its node; switching it off too.
    let mut doc = Document::new(g.clone());
    let mask = g.mask_of(NodeId(2)).unwrap().id;
    doc.apply(Command::SetParam {
        id: mask,
        key: "x".into(),
        value: 70.0.into(),
    })
    .unwrap();
    assert!(!r.is_cached(doc.graph(), last));
    doc.apply(Command::SetEnabled {
        id: mask,
        enabled: false,
    })
    .unwrap();
    assert!(!r.is_cached(doc.graph(), last));
    // A disabled mask is the same as none.
    let mut plain = g.clone();
    plain = Graph::from_nodes(
        plain
            .nodes()
            .iter()
            .filter(|n| n.id != mask)
            .map(|n| {
                let mut n = n.clone();
                n.masks.retain(|m| *m != mask);
                n
            })
            .collect(),
    )
    .unwrap();
    let a = r.readback_output(doc.graph(), last, Quality::Full);
    let b = r.readback_output(&plain, last, Quality::Full);
    assert_eq!(a, b);
}

/// Renders `graph` (full quality, viewing its last node) at `display` and compares against
/// `tests/golden/<name>`, allowing 2 levels per channel for GPU differences.
fn golden(gpu: &Gpu, photo: &SourceImage, graph: &Graph, display: (u32, u32), name: &str) {
    let mut r = renderer(gpu, photo);
    r.set_display_size(display.0, display.1);
    r.render(graph, graph.last(), Quality::Full);
    let (w, h, pixels) = r.readback_display().unwrap();
    golden_pixels(w, h, &pixels, name);
}

/// Compares display pixels with golden image `name` (or writes it, blessing).
fn golden_pixels(w: u32, h: u32, pixels: &[u8], name: &str) {
    let pixels = pixels.to_vec();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("GRAFT_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::from_raw(w, h, pixels)
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("blessed {}", path.display());
        return;
    }
    let golden = image::open(&path)
        .unwrap_or_else(|e| {
            panic!(
                "{}: {e} (run with GRAFT_BLESS=1 to create it)",
                path.display()
            )
        })
        .into_rgba8();
    assert_eq!(golden.dimensions(), (w, h), "golden size");
    let diff = max_channel_diff(golden.as_raw(), &pixels);
    assert!(diff <= 2, "{name}: max channel difference {diff} (> 2)");
}

#[test]
fn zoomed_view_places_pixels_one_to_one() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(64, 48);
    let mut r = renderer(&gpu, &source);
    let empty = Graph::default();
    // 100% zoom, the image's (10, 5) at the display's top-left; the display reaches past the
    // image's right and bottom edges.
    r.set_display_size(60, 50);
    r.set_view_transform(Some(ViewTransform {
        origin: (10.0, 5.0),
        scale: (1.0, 1.0),
    }));
    assert_eq!(r.proxy_level(), 0, "100% needs full resolution");
    r.render(&empty, None, Quality::Proxy);
    let (w, _, out) = r.readback_display().unwrap();
    for y in 0..50u32 {
        for x in 0..60u32 {
            let i = ((y * w + x) * 4) as usize;
            let px = &out[i..i + 4];
            let (sx, sy) = (x + 10, y + 5);
            if sx < 64 && sy < 48 {
                let j = ((sy * 64 + sx) * 4) as usize;
                assert_eq!(px[3], 255, "({x},{y}) should be opaque");
                let want = &source.rgba8()[j..j + 3];
                for (c, (got, want)) in px.iter().zip(want).enumerate() {
                    assert!(
                        got.abs_diff(*want) <= 1,
                        "({x},{y}) channel {c}: {got} vs {want}"
                    );
                }
            } else {
                assert_eq!(px, [0, 0, 0, 0], "({x},{y}) is outside the image");
            }
        }
    }
}

#[test]
fn fitted_view_has_transparent_margins() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::from_rgba8("flat", 80, 40, [200, 120, 40, 255].repeat(3200));
    let mut r = renderer(&gpu, &source);
    // Half size, placed 7 px from the left and 3 px from the top of a 60 × 30 display.
    r.set_display_size(60, 30);
    r.set_view_transform(Some(ViewTransform {
        origin: (-14.0, -6.0),
        scale: (0.5, 0.5),
    }));
    r.render(&Graph::default(), None, Quality::Full);
    let (w, _, out) = r.readback_display().unwrap();
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [out[i], out[i + 1], out[i + 2], out[i + 3]]
    };
    assert_eq!(px(3, 15), [0, 0, 0, 0]);
    assert_eq!(px(30, 1), [0, 0, 0, 0]);
    assert_eq!(px(50, 15), [0, 0, 0, 0], "right of the 40 px wide image");
    let inside = px(20, 10);
    assert_eq!(inside[3], 255);
    assert!(
        inside[0].abs_diff(200) <= 1 && inside[2].abs_diff(40) <= 1,
        "{inside:?}"
    );
}

#[test]
fn proxy_level_follows_zoom() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::from_rgba8("flat", 400, 300, [90, 90, 90, 255].repeat(120_000));
    let mut r = renderer(&gpu, &source);
    r.set_display_size(100, 100);
    for (scale, level) in [
        (2.0, 0),
        (1.0, 0),
        (0.6, 0),
        (0.5, 1),
        (0.3, 1),
        (0.25, 2),
        (0.1, 3),
    ] {
        r.set_view_transform(Some(ViewTransform {
            origin: (0.0, 0.0),
            scale: (scale, scale),
        }));
        assert_eq!(r.proxy_level(), level, "scale {scale}");
    }
}

fn raw_samples() -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/raw");
    let Ok(manifest) = std::fs::read_to_string(dir.join("samples.tsv")) else {
        return Vec::new();
    };
    manifest
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| dir.join(l.split('\t').next().unwrap()))
        .filter(|p| {
            let ok = p.exists();
            if !ok {
                eprintln!(
                    "skipping missing RAW sample {} (run tools/fetch-raw-samples.py)",
                    p.display()
                );
            }
            ok
        })
        .collect()
}

/// A RAW photo's chain with a Look, as the presets without a Film build it.
fn raw_chain() -> Graph {
    chain(&[
        (NodeKind::Lens, &[]),
        (NodeKind::Exposure, &[("ev", 0.7.into())]),
        (NodeKind::Contrast, &[("contrast", 15.0.into())]),
        (NodeKind::Look, &[]),
    ])
}

#[test]
fn raw_samples_develop_cleanly() {
    let Some(gpu) = gpu() else { return };
    for path in raw_samples() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = SourceImage::load(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(source.is_raw());
        let mut r = renderer(&gpu, &source);
        // Developed working image: finite everywhere.
        let linear = r.readback_output(&Graph::default(), None, Quality::Full);
        assert_eq!((linear.width, linear.height), (source.width, source.height));
        assert!(
            linear.rgba.iter().all(|v| v.is_finite()),
            "{name}: NaN or infinity"
        );
        // As the app opens it, at viewer size: a sensibly exposed picture.
        let start = source
            .start
            .unwrap_or_else(|| panic!("{name}: not measured"));
        assert!((0.0..2.0).contains(&start), "{name}: starts at {start}");
        r.set_display_size(source.width / 8, source.height / 8);
        let start = Some(presets::Start::Measured(start));
        let (g, _) = presets::build(presets::DEFAULT, start, 1).unwrap();
        r.render(&g, g.last(), Quality::Full);
        let (_, _, px) = r.readback_display().unwrap();
        let n = px.len() / 4;
        let mean = px
            .chunks(4)
            .map(|p| (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0)
            .sum::<f64>()
            / n as f64;
        let clipped = px
            .chunks(4)
            .filter(|p| p[0] == 255 && p[1] == 255 && p[2] == 255)
            .count() as f64
            / n as f64;
        eprintln!("{name}: mean {mean:.0}, {:.1}% white", clipped * 100.0);
        assert!((40.0..200.0).contains(&mean), "{name}: mean level {mean}");
        assert!(
            clipped < 0.2,
            "{name}: {:.0}% clipped to white",
            clipped * 100.0
        );
    }
}

#[test]
fn golden_raw_ricoh() {
    let Some(gpu) = gpu() else { return };
    let Some(path) = raw_samples()
        .into_iter()
        .find(|p| p.ends_with("ricoh-gr3.dng"))
    else {
        return;
    };
    let photo = SourceImage::load(&path).unwrap();
    golden(
        &gpu,
        &photo,
        &raw_chain(),
        fit_height(&photo, 320),
        "raw_ricoh_gr3_look.png",
    );
}

/// A source split at `edge` (x): dark grey on the left, light orange on the right.
fn split_card(w: u32, h: u32, edge: u32) -> SourceImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(if x < edge {
                &[40, 40, 40, 255]
            } else {
                &[230, 160, 90, 255]
            });
        }
    }
    SourceImage::from_rgba8("split", w, h, rgba)
}

/// One RGBA8 pixel of a readback.
fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

/// A renderer showing `source` 1:1 in a viewer of its size.
fn identity_view(gpu: &Gpu, source: &SourceImage) -> Renderer {
    let mut r = renderer(gpu, source);
    r.set_display_size(source.width, source.height);
    r.set_view_transform(Some(ViewTransform {
        origin: (0.0, 0.0),
        scale: (1.0, 1.0),
    }));
    r
}

#[test]
fn loupe_magnifies_plainly_around_its_focus() {
    let Some(gpu) = gpu() else { return };
    // An edge 20 px right of the focus: at 2× it shows 40 px right of the square's centre.
    let source = split_card(512, 384, 276);
    let mut r = identity_view(&gpu, &source);
    let loupe = Loupe {
        focus: (256.0, 192.0),
        scale: 1.0,
        zoom: LoupeZoom::X2,
        size: Loupe::SIZE,
    };
    assert!(r.set_loupe(Some(loupe)).is_some(), "a texture for the UI");
    let info = r.render(&Graph::default(), None, Quality::Full);
    let placement = info.loupe.expect("drawn");
    assert_eq!(placement.frame, (146.0, 82.0));
    assert_eq!(placement.texture, (114.0, 50.0));
    let (w, h, out) = r.readback_loupe().unwrap();
    assert_eq!((w, h), (220 + 64, 220 + 64));
    let px = |x, y| pixel(&out, w, x, y);
    // Texture x 32 + 110 is the square's centre; the edge lands at 142 + 40 = 182, exactly
    // (the middle is plain; only the outer 26 px bend).
    let (dark, light) = (px(180, 142), px(183, 142));
    assert!(dark[0] < 60 && dark[3] == 255, "left of the edge: {dark:?}");
    assert!(
        light[0] > 200 && light[1] > 130,
        "right of the edge: {light:?}"
    );
    // The middle shows the picture as it is: no tint, no crosshair at 2×.
    let middle = px(142, 142);
    for (c, v) in middle[..3].iter().enumerate() {
        assert!((*v as i32 - 40).abs() <= 2, "middle channel {c}: {v}");
    }
    // The light outline at the top edge, over the dark picture.
    assert!(px(142, 32)[0] > 180, "outline: {:?}", px(142, 32));
    // A soft shadow below the square, none in the far corner, none past the rounded corner.
    let below = px(142, 32 + 220 + 6);
    assert!(below[3] > 20 && below[3] < 90, "shadow: {below:?}");
    assert_eq!(px(0, 0)[3], 0);
    assert!(px(33, 33)[3] < 80, "rounded corner: {:?}", px(33, 33));
}

#[test]
fn loupe_bends_at_its_edges() {
    let Some(gpu) = gpu() else { return };
    // The colour edge 50 px right of the focus: plainly 100 px right of the square's centre,
    // 10 px inside its right edge (texture x 242). The bend shows more picture there, so the
    // edge comes in, to about 237.
    let source = split_card(512, 384, 276);
    let mut r = identity_view(&gpu, &source);
    r.set_loupe(Some(Loupe {
        focus: (226.0, 192.0),
        scale: 1.0,
        zoom: LoupeZoom::X2,
        size: Loupe::SIZE,
    }));
    r.render(&Graph::default(), None, Quality::Full);
    let (w, _, out) = r.readback_loupe().unwrap();
    let (dark, light) = (pixel(&out, w, 235, 142), pixel(&out, w, 239, 142));
    assert!(dark[0] < 60, "inside the bent edge: {dark:?}");
    assert!(light[0] > 200, "past the bent edge: {light:?}");
}

#[test]
fn loupe_moves_without_rendering() {
    let Some(gpu) = gpu() else { return };
    let source = split_card(512, 384, 276);
    let mut r = identity_view(&gpu, &source);
    let mut loupe = Loupe {
        focus: (256.0, 192.0),
        scale: 1.0,
        zoom: LoupeZoom::X2,
        size: Loupe::SIZE,
    };
    // Nothing rendered yet: nothing to show.
    r.set_loupe(Some(loupe));
    assert!(r.render_loupe().is_none());
    r.render(&Graph::default(), None, Quality::Full);
    let (w, _, before) = r.readback_loupe().unwrap();
    // 30 px left: the edge moves 60 px right in the square.
    loupe.focus.0 -= 30.0;
    assert!(
        r.set_loupe(Some(loupe)).is_none(),
        "same size: same texture"
    );
    let placement = r.render_loupe().expect("drawn");
    assert_eq!(placement.frame, (116.0, 82.0));
    let (_, _, after) = r.readback_loupe().unwrap();
    assert!(pixel(&before, w, 200, 142)[0] > 200);
    assert!(pixel(&after, w, 200, 142)[0] < 60);
    assert!(pixel(&after, w, 243, 142)[0] > 200);
    // Switched off: renders leave it alone.
    r.set_loupe(None);
    assert!(r.render_loupe().is_none());
    assert!(
        r.render(&Graph::default(), None, Quality::Full)
            .loupe
            .is_none()
    );
}

#[test]
fn loupe_at_1_to_1_shows_full_resolution_pixels() {
    let Some(gpu) = gpu() else { return };
    // A one-pixel checkerboard, shown at a quarter size: the viewer sees flat grey.
    let (w, h) = (1024u32, 768u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = if (x + y) % 2 == 0 { 0 } else { 255 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let source = SourceImage::from_rgba8("checker", w, h, rgba);
    let mut r = renderer(&gpu, &source);
    r.set_display_size(256, 192);
    r.set_view_transform(Some(ViewTransform {
        origin: (0.0, 0.0),
        scale: (0.25, 0.25),
    }));
    r.set_loupe(Some(Loupe {
        focus: (128.3, 96.7),
        scale: 0.5,
        zoom: LoupeZoom::Actual,
        size: Loupe::SIZE,
    }));
    let placement = r
        .render(&Graph::default(), None, Quality::Full)
        .loupe
        .unwrap();
    assert_eq!(placement.magnification, 4.0);
    let (tw, _, out) = r.readback_loupe().unwrap();
    // Inside the square (16..126), clear of the outline, inner shadow and crosshair: every
    // pixel is one source pixel, black or white, alternating.
    for x in 50..90 {
        let (a, b) = (pixel(&out, tw, x, 40)[0], pixel(&out, tw, x + 1, 40)[0]);
        assert!(
            (a < 8 && b > 247) || (a > 247 && b < 8),
            "pixels {x}, {}: {a} {b}",
            x + 1
        );
    }
}

#[test]
fn loupe_crosshair_at_strong_zooms() {
    let Some(gpu) = gpu() else { return };
    let source = split_card(512, 384, 500);
    let mut r = identity_view(&gpu, &source);
    let mut centre = |zoom| {
        r.set_loupe(Some(Loupe {
            focus: (200.0, 192.0),
            scale: 1.0,
            zoom,
            size: Loupe::SIZE,
        }));
        r.render(&Graph::default(), None, Quality::Full);
        let (w, _, out) = r.readback_loupe().unwrap();
        (pixel(&out, w, 142, 142)[0], pixel(&out, w, 142, 152)[0])
    };
    // Flat dark grey (40) everywhere but the crosshair, 6 px each way from the centre.
    let (x2, x2_off) = centre(LoupeZoom::X2);
    let (x4, x4_off) = centre(LoupeZoom::X4);
    assert!((x2 as i32 - 40).abs() <= 2 && (x2_off as i32 - 40).abs() <= 2);
    assert!(x4 > 90, "crosshair at 4×: {x4}");
    assert!((x4_off as i32 - 40).abs() <= 2, "beyond its arms: {x4_off}");
}

#[test]
fn golden_loupe_stairwell() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000462-stairwell.jpg");
    let g = standard();
    let display = (480, 360);
    let mut r = renderer(&gpu, &source);
    r.set_display_size(display.0, display.1);
    let output = g.output_size(g.last(), (source.width, source.height));
    let scale = (display.1 as f64 / output.1 as f64).min(display.0 as f64 / output.0 as f64);
    r.set_view_transform(Some(ViewTransform {
        origin: (-(display.0 as f64 / scale - output.0 as f64) / 2.0, 0.0),
        scale: (scale, scale),
    }));
    r.set_loupe(Some(Loupe {
        focus: (230.0, 140.0),
        scale: 1.0,
        zoom: LoupeZoom::X4,
        size: Loupe::SIZE,
    }));
    r.render(&g, g.last(), Quality::Full);
    let (w, h, pixels) = r.readback_loupe().unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/loupe_stairwell.png");
    if std::env::var_os("GRAFT_BLESS").is_some() {
        image::RgbaImage::from_raw(w, h, pixels)
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("blessed {}", path.display());
        return;
    }
    let golden = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (GRAFT_BLESS=1 creates it)", path.display()))
        .into_rgba8();
    let diff = max_channel_diff(golden.as_raw(), &pixels);
    assert!(diff <= 2, "loupe: max channel difference {diff} (> 2)");
}

/// An RGGB mosaic of a flat orange (white-balanced `rgb`), with a disc 3.5× brighter in which
/// green passes saturation while red and blue don't.
fn clipped_orange() -> SourceImage {
    use graft_raw::{Layout, Metadata, RawImage};
    let (w, h) = (96u32, 64u32);
    let wb = [2.0f32, 1.0, 1.6];
    let rgb = [0.45f32, 0.30, 0.12];
    let pattern: [[u8; 6]; 6] = [[0, 1, 0, 1, 0, 1], [1, 2, 1, 2, 1, 2]]
        .repeat(3)
        .try_into()
        .unwrap();
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let c = pattern[(y % 6) as usize][(x % 6) as usize] as usize;
            let inside = ((x as f32 - 48.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt() < 16.0;
            let v = rgb[c] * if inside { 3.5 } else { 1.0 } / wb[c];
            data.push((64.0 + v * 4000.0).min(4064.0) as u16);
        }
    }
    let raw = RawImage {
        width: w,
        height: h,
        layout: Layout::Mosaic {
            pattern,
            xtrans: false,
        },
        data,
        black: [[64.0; 6]; 6],
        white: 4064.0,
        as_shot: wb,
        cam_xyz: None,
        rgb_cam: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        flip: 0,
        baseline_exposure: 0.0,
        meta: Metadata::default(),
    };
    SourceImage::from_raw("clipped orange", raw)
}

#[test]
fn clipped_highlights_keep_their_colour() {
    let Some(gpu) = gpu() else { return };
    let source = clipped_orange();
    let mut r = renderer(&gpu, &source);
    let out = r.readback_output(&Graph::default(), None, Quality::Full);
    let chromaticity = |x: u32, y: u32| {
        // 4 × 4 average, so the demosaic's pattern doesn't matter.
        let mut c = [0.0f32; 3];
        for yy in y..y + 4 {
            for xx in x..x + 4 {
                let i = ((yy * out.width + xx) * 4) as usize;
                for k in 0..3 {
                    c[k] += out.rgba[i + k];
                }
            }
        }
        let sum: f32 = c.iter().sum();
        c.map(|v| v / sum)
    };
    let outside = chromaticity(6, 6);
    let inside = chromaticity(46, 30);
    // Plain clipping would make the disc yellow (red and green both cut to green's
    // saturation): its red share would drop by about a fifth.
    for k in 0..3 {
        assert!(
            (inside[k] - outside[k]).abs() < 0.03,
            "channel {k}: inside {inside:?} vs outside {outside:?}"
        );
    }
}

/// Every shader compiles with DirectX's own compiler, which is stricter than Vulkan's drivers
/// (it can't write to `v[i]` with a computed `i`) and is what a PC without Vulkan gets. Runs on
/// a software renderer too, so on GitHub's machines.
#[cfg(target_os = "windows")]
#[test]
fn every_shader_compiles_on_directx() {
    let options = GpuOptions {
        backends: graft_render::wgpu::Backends::DX12,
        ..GpuOptions::default()
    };
    let gpu = Gpu::new(&options).expect("Windows always has DirectX 12");
    // A RAW photo's passes, then the nodes'.
    let source = clipped_orange();
    let mut r = renderer(&gpu, &source);
    let graph = chain(&[(NodeKind::Look, &[])]);
    let out = r.readback_output(&graph, graph.last(), Quality::Full);
    assert_eq!((out.width, out.height), (source.width, source.height));
}

#[test]
fn raw_samples_find_their_lens_profiles() {
    let expected = [
        ("sony-a7m3", Some("Sony FE 16-35mm f/2.8 GM")),
        ("nikon-z6", Some("Nikon Nikkor Z 24-70mm f/4 S")),
        ("fujifilm-xt3-xtrans", Some("Fujifilm XF35mmF2 R WR")),
        ("canon-eos-r6", Some("Canon RF 70-200mm F2.8L IS USM")),
        (
            "olympus-em1m3",
            Some("Olympus M.Zuiko Digital ED 12-40mm f/2.8 Pro"),
        ),
        // A fixed-lens camera: its own lens, measured with and without the wide converter.
        ("ricoh-gr3", Some("Ricoh GR III & compatibles + GW-4")),
        // No lens name in the file.
        ("panasonic-g9", None),
        ("apple-iphone12pro-linear", None),
    ];
    for path in raw_samples() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let source = SourceImage::load(&path).unwrap();
        let found = source.lens.as_ref().map(|c| c.lens.as_str());
        let want = expected
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, l)| *l)
            .unwrap_or_else(|| panic!("{name}: not in the expected list"));
        assert_eq!(found, want, "{name}");
    }
}

#[test]
fn xtrans_refinement_changes_detail_not_tone() {
    let Some(gpu) = gpu() else { return };
    let Some(path) = raw_samples()
        .into_iter()
        .find(|p| p.to_string_lossy().contains("xtrans"))
    else {
        return;
    };
    let fast = SourceImage::load_fast(&path).unwrap();
    assert!(fast.refinable());
    let mut better = fast.clone();
    better.refine();
    assert!(!better.refinable(), "Markesteijn ran");

    let mut r = renderer(&gpu, &fast);
    r.set_display_size(624, 417);
    let mean = |img: &LinearImage| {
        let mut m = [0.0f64; 3];
        for p in img.rgba.as_chunks::<4>().0 {
            for c in 0..3 {
                m[c] += p[c] as f64;
            }
        }
        m.map(|v| v / (img.rgba.len() / 4) as f64)
    };
    let before = r.readback_output(&Graph::default(), None, Quality::Proxy);
    r.replace_source(&better);
    let after = r.readback_output(&Graph::default(), None, Quality::Proxy);
    assert_ne!(
        before.rgba, after.rgba,
        "the refined photo replaced the first"
    );
    let (a, b) = (mean(&before), mean(&after));
    for c in 0..3 {
        assert!(
            (a[c] - b[c]).abs() / a[c] < 0.02,
            "channel {c}: mean {} vs {}",
            a[c],
            b[c]
        );
    }
}

#[test]
fn film_at_mix_0_returns_its_input_exactly() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(128, 64);
    let mut r = renderer(&gpu, &source);
    let at = |mix: f64| {
        chain(&[
            (NodeKind::Exposure, &[("ev", 0.5.into())]),
            (
                NodeKind::Film,
                &[("stock", "vivid-slide-100".into()), ("mix", mix.into())],
            ),
        ])
    };
    let input = r.readback_output(&at(0.0), Some(at(0.0).nodes()[0].id), Quality::Full);
    let g = at(0.0);
    assert_eq!(r.readback_output(&g, g.last(), Quality::Full), input);
    // And it does something at 100.
    let g = at(100.0);
    assert_ne!(r.readback_output(&g, g.last(), Quality::Full), input);
}

#[test]
fn film_reuses_what_a_change_leaves_alone() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(256, 128);
    let mut r = renderer(&gpu, &source);
    r.set_display_size(256, 128);
    let mut values: Vec<(&str, Value)> = vec![("bloom", 40.0.into())];
    let mut render = |change: Option<(&'static str, Value)>| {
        if let Some((key, value)) = change {
            values.retain(|(k, _)| *k != key);
            values.push((key, value));
        }
        let g = chain(&[(NodeKind::Film, &values)]);
        let info = r.render(&g, g.last(), Quality::Full);
        (info.nodes_run, info.stages_run)
    };
    // Halation, the negative, its edge effects, bloom's glow.
    assert_eq!(render(None), (1, 4));
    // Grain is added to the developed negative: nothing before it runs again.
    assert_eq!(render(Some(("grain_amount", 80.0.into()))), (1, 0));
    assert_eq!(render(Some(("grain", false.into()))), (1, 0));
    // The print: only bloom's glow (a print) again.
    assert_eq!(render(Some(("print_exposure", 0.5.into()))), (1, 1));
    // Halation: it, the negative it exposes and what follows.
    assert_eq!(render(Some(("halation_amount", 70.0.into()))), (1, 4));
    // Film exposure: everything.
    assert_eq!(render(Some(("exposure", 1.0.into()))), (1, 4));
    // Back: the output and everything before it are still cached...
    assert_eq!(render(Some(("exposure", 0.0.into()))), (0, 0));
    // ...so new grain there develops nothing again either.
    assert_eq!(render(Some(("grain", true.into()))), (1, 0));
}

#[test]
fn film_grain_in_the_proxy_is_the_full_render_averaged() {
    let Some(gpu) = gpu() else { return };
    // Flat grey: only grain varies.
    let (w, h) = (1024, 768);
    let source =
        SourceImage::from_rgba8("grey", w, h, [118, 118, 118, 255].repeat((w * h) as usize));
    let mut r = renderer(&gpu, &source);
    let g = chain(&[(NodeKind::Film, &[("halation", false.into())])]);
    let full = r.readback_output(&g, g.last(), Quality::Full);
    r.set_display_size(256, 192);
    let proxy = r.readback_output(&g, g.last(), Quality::Proxy);
    assert_eq!((proxy.width, proxy.height), (256, 192), "level 2");
    let stats = |v: &[f32]| {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        let var = v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32;
        (m, var.sqrt())
    };
    let mut averaged = Vec::new();
    for y in 0..192 {
        for x in 0..256 {
            let mut sum = 0.0;
            for j in 0..4 {
                for i in 0..4 {
                    sum += full.pixel(4 * x + i, 4 * y + j)[1];
                }
            }
            averaged.push(sum / 16.0);
        }
    }
    let direct: Vec<f32> = proxy.rgba.chunks(4).map(|p| p[1]).collect();
    let (ma, sa) = stats(&averaged);
    let (md, sd) = stats(&direct);
    assert!((ma - md).abs() < 0.01, "mean {ma} vs {md}");
    assert!(
        sa > 0.0 && sd > sa * 0.65 && sd < sa * 1.5,
        "std {sa} vs {sd}"
    );
    // The same film twice is the same grain.
    assert_eq!(r.readback_output(&g, g.last(), Quality::Full), full);
}

#[test]
fn golden_film_grain_at_100_percent() {
    let Some(gpu) = gpu() else { return };
    // A 6 MP frame's grain, a 256 × 128 crop at 100%: a soft ramp, dark to light, on
    // the default stock and a coarse black-and-white one.
    let (w, h) = (3000, 2000);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            let v = (40.0 + 180.0 * x as f32 / (w - 1) as f32) as u8;
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let source = SourceImage::from_rgba8("ramp", w, h, rgba);
    for (name, values) in [
        (
            "film_grain_warm_400_100.png",
            vec![("halation", false.into())],
        ),
        (
            "film_grain_mono_400_100.png",
            vec![
                ("stock", "mono-400".into()),
                ("paper", "fibre-neutral".into()),
                ("halation", false.into()),
            ],
        ),
    ] {
        let mut r = renderer(&gpu, &source);
        r.set_display_size(256, 128);
        r.set_view_transform(Some(ViewTransform {
            origin: (1400.0, 900.0),
            scale: (1.0, 1.0),
        }));
        let g = chain(&[(NodeKind::Film, &values)]);
        r.render(&g, g.last(), Quality::Full);
        let (w, h, pixels) = r.readback_display().unwrap();
        golden_pixels(w, h, &pixels, name);
    }
}

#[test]
fn golden_film_warm_portrait_card() {
    let Some(gpu) = gpu() else { return };
    // A stop over: the card's top row (scene white) rolls off rather than clipping.
    let g = chain(&[
        (NodeKind::Exposure, &[("ev", 1.0.into())]),
        (NodeKind::Film, &[]),
    ]);
    golden(
        &gpu,
        &test_card(256, 128),
        &g,
        (256, 128),
        "film_warm_portrait_card.png",
    );
}

#[test]
fn golden_film_mono_warm_fibre_stairwell() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000462-stairwell.jpg");
    let g = chain(&[(
        NodeKind::Film,
        &[
            ("stock", "mono-400".into()),
            ("paper", "fibre-warm".into()),
            ("grade", 3.0.into()),
            // A JPEG: the camera's curve is taken back first.
            ("input", "display".into()),
        ],
    )]);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "film_mono_warm_fibre_stairwell.png",
    );
}

#[test]
fn film_set_to_none_is_the_look_on_scene_light_and_nothing_on_a_picture() {
    let Some(gpu) = gpu() else { return };
    let source = test_card(256, 64);
    let mut r = renderer(&gpu, &source);
    let up = (NodeKind::Exposure, &[("ev", 1.0.into())][..]);
    let film = |input: &'static str, mix: f64| {
        chain(&[
            up,
            (
                NodeKind::Film,
                &[
                    ("stock", "none".into()),
                    ("input", input.into()),
                    ("mix", mix.into()),
                ],
            ),
            (NodeKind::Vignette, &[("amount", (-20.0).into())]),
        ])
    };
    for mix in [100.0, 40.0] {
        let look = chain(&[
            up,
            (NodeKind::Look, &[("mix", mix.into())]),
            (NodeKind::Vignette, &[("amount", (-20.0).into())]),
        ]);
        let film = film("scene", mix);
        let a = r.readback_output(&film, film.last(), Quality::Full);
        let b = r.readback_output(&look, look.last(), Quality::Full);
        assert_eq!(a.rgba, b.rgba, "mix {mix}");
        // The CPU's the same.
        let linear = r.readback_output(&Graph::default(), None, Quality::Full);
        let cpu = maths::render_cpu(&film, film.last(), &linear);
        let (worst, over) = compare(&a, &cpu, 2e-3);
        assert!(over <= 0.0, "mix {mix}: {worst}");
    }
    let without = chain(&[up, (NodeKind::Vignette, &[("amount", (-20.0).into())])]);
    let film = film("display", 100.0);
    let a = r.readback_output(&film, film.last(), Quality::Full);
    let b = r.readback_output(&without, without.last(), Quality::Full);
    assert_eq!(a.rgba, b.rgba);
}

// ── Preset node ──────────────────────────────────────────────────────────────────────────────

/// Exposure → Preset node (Contrast 30, Burn 40, Grain `grain`, at `mix`; `framed`: then a
/// Border) → Vignette, in a document; and the Preset node's id.
fn preset_chain(mix: f64, framed: bool, grain: f64) -> (Graph, NodeId) {
    let mut look = vec![
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 30.0.into())]),
        ),
        (NodeKind::Burn, Params::with(&[("amount", 40.0.into())])),
        (NodeKind::Grain, Params::with(&[("amount", grain.into())])),
    ];
    if framed {
        look.push((NodeKind::Border, Params::default()));
    }
    let mut doc = Document::new(chain(&[
        (NodeKind::Exposure, &[("ev", 0.3.into())]),
        (NodeKind::Vignette, &[("amount", (-25.0).into())]),
    ]));
    let id = doc
        .apply(Command::InsertNode {
            after: Some(NodeId(1)),
            kind: NodeKind::Preset,
            params: Params::with(&[("mix", mix.into())]),
        })
        .unwrap()
        .unwrap();
    doc.apply(Command::SetPreset {
        id,
        link: Box::new(graft_core::PresetLink {
            id: "test".into(),
            name: "Test".into(),
            version: 1,
            linked: true,
            graph: Graph::chain(&look).unwrap(),
        }),
    })
    .unwrap();
    ((**doc.graph()).clone(), id)
}

#[test]
fn preset_node_is_its_preset_mixed_over_its_input() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000451-spire.jpg").crop(600, 700, 320, 240);
    let mut r = renderer(&gpu, &source);
    let linear = r.readback_output(&Graph::default(), None, Quality::Full);
    let (g, id) = preset_chain(60.0, false, 0.0);
    // Against the CPU reference, every node.
    for node in g.nodes() {
        let (worst, over) = compare(
            &r.readback_output(&g, Some(node.id), Quality::Full),
            &maths::render_cpu_with(&g, Some(node.id), &linear, None),
            1e-2,
        );
        assert!(over <= 1e-3, "node {:?}: worst {worst}", node.kind);
    }
    // Exactly the same branch merged back by a Blend at 60, built by hand.
    let mut doc = Document::new(chain(&[(NodeKind::Exposure, &[("ev", 0.3.into())])]));
    let mut at = None;
    for (kind, values) in [
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 30.0.into())]),
        ),
        (NodeKind::Burn, Params::with(&[("amount", 40.0.into())])),
        (NodeKind::Grain, Params::with(&[("amount", 0.0.into())])),
    ] {
        at = doc
            .apply(match at {
                None => Command::StartBranch {
                    from: Some(NodeId(1)),
                    kind,
                    params: values,
                },
                Some(after) => Command::InsertNode {
                    after: Some(after),
                    kind,
                    params: values,
                },
            })
            .unwrap();
    }
    let blend = doc
        .apply(Command::AddBlend {
            after: NodeId(1),
            second: at.unwrap(),
        })
        .unwrap()
        .unwrap();
    doc.apply(Command::SetParam {
        id: blend,
        key: "mix".into(),
        value: 60.0.into(),
    })
    .unwrap();
    let by_hand = doc.graph();
    let mut fresh = renderer(&gpu, &source);
    let (worst, over) = compare(
        &r.readback_output(&g, Some(id), Quality::Full),
        &fresh.readback_output(by_hand, Some(blend), Quality::Full),
        1e-3,
    );
    assert!(over == 0.0, "worst {worst}, {:.2}% over", over * 100.0);
}

#[test]
fn a_preset_nodes_mix_reruns_only_its_blend() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000451-spire.jpg").crop(600, 700, 320, 240);
    let mut r = renderer(&gpu, &source);
    r.set_display_size(160, 120);
    let (g, id) = preset_chain(60.0, false, 15.0);
    let first = r.render(&g, g.last(), Quality::Full);
    // Exposure, Contrast, Burn, Grain, the Blend, Vignette.
    assert_eq!(first.nodes_run, 6);
    let g2 = with_param(&g, id, "mix", 30.0.into());
    // The Blend and the Vignette below it.
    assert_eq!(r.render(&g2, g2.last(), Quality::Full).nodes_run, 2);
    // A framing preset: its size, and its Mix doesn't apply.
    let (framed, fid) = preset_chain(60.0, true, 15.0);
    let size = framed.output_size(framed.last(), (320, 240));
    assert!(size.0 > 320 && size.1 > 240);
    let out = r.readback_output(&framed, framed.last(), Quality::Full);
    assert_eq!((out.width, out.height), size);
    let half = with_param(&framed, fid, "mix", 10.0.into());
    let (worst, _) = compare(
        &r.readback_output(&half, half.last(), Quality::Full),
        &out,
        1e-6,
    );
    assert_eq!(worst, 0.0);
}

#[test]
fn golden_preset_node_spire() {
    let Some(gpu) = gpu() else { return };
    let photo = photo("R0000451-spire.jpg");
    let (g, _) = preset_chain(70.0, false, 15.0);
    golden(
        &gpu,
        &photo,
        &g,
        fit_height(&photo, 256),
        "preset_node_70_spire.png",
    );
}

#[test]
fn small_renders_are_the_viewer_reduced() {
    let Some(gpu) = gpu() else { return };
    let source = photo("R0000451-spire.jpg");
    let mut r = renderer(&gpu, &source);
    let (g, _) = preset_chain(70.0, true, 0.0);
    // A thumbnail: 160 wide, the framed output's aspect.
    let (w, h, small) = r.render_small(&g, g.last(), 160).unwrap();
    let out = g.output_size(g.last(), (source.width, source.height));
    assert_eq!(w, 160);
    assert_eq!(h, (out.1 as f64 * 160.0 / out.0 as f64).round() as u32);
    // Exactly what the viewer shows at that size while it renders its proxy.
    r.set_display_size(w, h);
    r.render(&g, g.last(), Quality::Proxy);
    let (_, _, shown) = r.readback_display().unwrap();
    assert_eq!(small, shown);
    // The viewer's display is untouched by another small render.
    let _ = r.render_small(&Graph::default(), None, 160);
    let (_, _, again) = r.readback_display().unwrap();
    assert_eq!(again, shown);
}
