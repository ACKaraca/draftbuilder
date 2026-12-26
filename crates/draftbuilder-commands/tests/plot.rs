//! The plot command: the page, the scale on paper, the area, both formats, the typed form, and what it
//! refuses. A plot changes nothing in the document.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_command::{CommandLine, Submitted, Target};
use common::Env;
use serde_json::{Value, json};

const PLOT: &str = "draftbuilder.plot.file";

/// A drawing in meters with a wall of 20 m by 10 m.
fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "meter"}));
    env.session.units = vec![*arc_base::Unit::by_name("meter").unwrap()];
    let corners = [
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 10.0],
        [0.0, 10.0],
        [0.0, 0.0],
    ];
    env.run("draftbuilder.draw.line", json!({"points": corners}));
    env
}

fn plot(env: &mut Env, name: &str, mut params: Value) -> (Value, String) {
    params["path"] = json!(env.path(name));
    let result = env.run(PLOT, params);
    let bytes = std::fs::read(env.path(name)).unwrap();
    (result, String::from_utf8_lossy(&bytes).into_owned())
}

/// The bounding box of the absolute `M x y` and `L x y` points of the paths of an SVG.
fn drawn_size(svg: &str) -> [f64; 2] {
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for path in svg.split(" d=\"").skip(1) {
        let data = path.split('"').next().unwrap();
        let numbers: Vec<f64> = data
            .split(|c: char| c.is_ascii_alphabetic() || c == ' ' || c == ',')
            .filter_map(|n| n.parse().ok())
            .collect();
        for point in numbers.chunks_exact(2) {
            for axis in 0..2 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
    }
    [high[0] - low[0], high[1] - low[1]]
}

fn is_size(svg: &str, expected: [f64; 2]) {
    let size = drawn_size(svg);
    let near = size.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(near, "{size:?} {expected:?}\n{svg}");
}

#[test]
fn a_plot_has_the_scale_on_paper_and_changes_nothing() {
    let mut env = drawing();
    let before = env.document.snapshot().revision();
    // 20 m by 10 m at 1:100 is 200 mm by 100 mm.
    let (result, svg) = plot(&mut env, "plan.svg", json!({"scale": 100.0}));
    assert_eq!(result["page"], json!([297.0, 210.0]));
    assert_eq!(result["cropped"], json!(false));
    is_size(&svg, [200.0, 100.0]);
    // Fitted: the 277 mm between the margins of an A4 page across.
    let (_, svg) = plot(&mut env, "fit.svg", json!({}));
    is_size(&svg, [277.0, 138.5]);
    let (result, pdf) = plot(
        &mut env,
        "plan.pdf",
        json!({"paper": "a3", "orientation": "portrait"}),
    );
    assert_eq!(result["page"], json!([297.0, 420.0]));
    assert!(pdf.starts_with("%PDF-"));
    assert_eq!(env.document.snapshot().revision(), before);
}

#[test]
fn an_area_larger_than_the_page_is_reported_and_a_window_plots_its_part() {
    let mut env = drawing();
    let (result, _) = plot(&mut env, "large.svg", json!({"scale": 10.0}));
    assert_eq!(result["cropped"], json!(true));
    // The corners come in any order; the window holds the lower left quarter.
    let window = json!([[10.0, 5.0], [-1.0, -1.0]]);
    let (result, svg) = plot(
        &mut env,
        "part.svg",
        json!({"scale": 100.0, "window": window}),
    );
    assert_eq!(result["cropped"], json!(false));
    assert!(svg.contains("clip"), "{svg}");
}

#[test]
fn a_refused_plot_leaves_the_file_as_it_was() {
    let mut env = drawing();
    env.write("kept.pdf", b"before");
    env.write("kept.jpg", b"before");
    let refused = [
        (json!({"scale": 0.0}), "kept.pdf", "db.cmd.value_invalid"),
        (
            json!({"window": [[0.0, 0.0], [0.0, 5.0]]}),
            "kept.pdf",
            "db.cmd.value_invalid",
        ),
        (json!({}), "kept.jpg", "db.cmd.plot_format_unknown"),
    ];
    for (mut params, name, code) in refused {
        params["path"] = json!(env.path(name));
        assert_eq!(env.invoke(PLOT, params).unwrap_err().code(), code);
        assert_eq!(std::fs::read(env.path(name)).unwrap(), b"before");
    }
    let outside = std::env::temp_dir().join("draftbuilder-outside.pdf");
    let error = env.invoke(PLOT, json!({"path": outside})).unwrap_err();
    assert_eq!(error.code(), "cmd.path.outside_roots");

    let mut empty = Env::new();
    empty.run("draftbuilder.drawing.new", json!({"unit": "meter"}));
    let path = empty.path("empty.pdf");
    let error = empty.invoke(PLOT, json!({"path": path})).unwrap_err();
    assert_eq!(error.code(), "draft.plot.option_invalid");
}

#[test]
fn the_typed_form_asks_for_every_setting() {
    let env = drawing();
    let path = env.path("typed plan.svg");
    let lines = [
        "PLOT",
        "Window",
        "-1,-1",
        "21,11",
        "A3",
        "Landscape",
        "50",
        &path,
    ];
    let mut line = CommandLine::new();
    let localized = BTreeMap::new();
    let mut last = None;
    for (seed, text) in (5_000..).zip(lines) {
        let target = Target {
            registry: &env.commands,
            document: &env.document,
            session: &env.session,
            selection: &[],
            localized: &localized,
            seed,
        };
        last = Some(line.submit(&target, text).unwrap());
    }
    let Some(Submitted::Ran(outcome)) = last else {
        panic!("{last:?}");
    };
    assert_eq!(outcome.value["page"], json!([420.0, 297.0]));
    // 20 m at 1:50 is 400 mm, the whole width between the margins.
    let svg = std::fs::read_to_string(path).unwrap();
    assert!((drawn_size(&svg)[1] - 200.0).abs() < 1e-3);
}

/// The size in pixels in the header of a PNG file.
fn png_size(bytes: &[u8]) -> [u32; 2] {
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let at = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
    [at(16), at(20)]
}

#[test]
fn an_image_has_the_pixels_of_the_page_and_shows_the_drawing() {
    let mut env = drawing();
    // A4 across is 297 mm by 210 mm; at 25.4 pixels per inch a pixel is a millimeter.
    let millimeter = json!({"scale": 100.0, "dpi": 25.4});
    let (result, _) = plot(&mut env, "plan.png", millimeter.clone());
    assert_eq!(result["page"], json!([297.0, 210.0]));
    assert_eq!(result["report"]["header"]["format"], "png");
    assert_eq!(result["report"]["items"], json!([]));
    let png = std::fs::read(env.path("plan.png")).unwrap();
    assert_eq!(png_size(&png), [297, 210]);

    // The TIFF holds three plain bytes a pixel after its header: the wall of 200 mm by 100 mm in the
    // middle of the page is dark, and the paper beside and inside it is white.
    let (result, _) = plot(&mut env, "plan.TIF", millimeter);
    assert_eq!(result["report"]["header"]["format"], "tiff");
    let tiff = std::fs::read(env.path("plan.TIF")).unwrap();
    let pixels = 297 * 210 * 3;
    assert!(tiff.starts_with(b"II*\0") && tiff.len() > pixels);
    let start = tiff.windows(4).position(|w| w == [255; 4]).unwrap();
    let red = |x: usize, y: usize| tiff[start + (y * 297 + x) * 3];
    let darkest = |xs: std::ops::Range<usize>, y| xs.map(|x| red(x, y)).min().unwrap();
    assert!(darkest(46..51, 105) < 160, "the left wall");
    assert_eq!(darkest(5..46, 105), 255);
    assert_eq!(darkest(52..245, 105), 255);

    let (_, _) = plot(&mut env, "default.png", json!({}));
    let png = std::fs::read(env.path("default.png")).unwrap();
    assert_eq!(png_size(&png), [3508, 2481], "300 pixels per inch");
}

#[test]
fn an_image_is_refused_with_a_wrong_resolution_or_too_many_pixels() {
    let mut env = drawing();
    for (name, dpi, code) in [
        ("a.pdf", 300.0, "db.cmd.value_invalid"),
        ("a.svg", 300.0, "db.cmd.value_invalid"),
        ("a.png", 0.0, "draft.raster.invalid"),
        ("a.tiff", 10_001.0, "draft.raster.invalid"),
        ("a.png", 2_000.0, "draft.raster.too_large"),
    ] {
        let path = env.path(name);
        let params = json!({"path": path, "dpi": dpi});
        let error = env.invoke(PLOT, params).unwrap_err();
        assert_eq!(error.code(), code, "{name} {dpi}");
        assert!(!std::path::Path::new(&path).exists());
    }
}

#[test]
fn the_preview_is_the_page_that_a_plot_writes() {
    let mut env = drawing();
    let page = env.run("draftbuilder.plot.preview", json!({}));
    assert_eq!(page["page"], json!([297.0, 210.0]));
    assert_eq!(page["layout"], json!(null));
    let params = json!({"paper": "a3", "orientation": "portrait", "scale": 0.01});
    let large = env.run("draftbuilder.plot.preview", params);
    assert_eq!(
        (&large["page"], &large["cropped"]),
        (&json!([297.0, 420.0]), &json!(true))
    );

    // The image has the pixels of the file of the same size.
    let (raster, _) = draftbuilder_commands::plot::preview(
        &env.document.snapshot(),
        &draftbuilder_commands::plot::PreviewParams::default(),
        1024,
    )
    .unwrap();
    assert!(raster.width <= 1024 && raster.width > 1000);
    let dark = raster.rgba.chunks(4).filter(|p| p[0] < 200).count();
    assert!(dark > 100, "{dark}");

    // Without settings the current space is shown.
    let new = json!({"operation": {"action": "new", "name": "Plan", "paper": "a2"}});
    env.run("draftbuilder.layout.edit", new);
    let set = json!({"operation": {"action": "set", "name": "Plan"}});
    env.run("draftbuilder.layout.edit", set);
    let page = env.run("draftbuilder.plot.preview", json!({}));
    assert_eq!(
        (&page["layout"], &page["page"]),
        (&json!("Plan"), &json!([594.0, 420.0]))
    );
    let missing = json!({"layout": "None"});
    assert!(env.invoke("draftbuilder.plot.preview", missing).is_err());
}
