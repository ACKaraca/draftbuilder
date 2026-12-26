//! Raster images: placing a file, the part and the look of it, its path in a saved file, and who may read it.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_draft::image::{IMAGE, Placed, field};
use common::Env;
use draftbuilder_commands::image;
use serde_json::{Value, json};

const ATTACH: &str = "draftbuilder.image.attach";
const SAVE: &str = "draftbuilder.drawing.save_dxf";

fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env
}

/// Writes an image of 96 by 48 pixels in the folder of `env`.
fn photo(env: &Env, name: &str) -> String {
    let path = env.path(name);
    let pixels = ::image::RgbImage::from_pixel(96, 48, ::image::Rgb([200, 10, 10]));
    pixels.save(&path).unwrap();
    path
}

fn attach(env: &mut Env, path: &str) -> Value {
    env.run(ATTACH, json!({"path": path, "points": [[10.0, 20.0]]}))["ids"][0].clone()
}

fn fail(env: &mut Env, command: &str, params: Value) -> &'static str {
    env.invoke(command, params).unwrap_err().code()
}

fn images(env: &Env) -> Vec<Placed> {
    let snapshot = env.document.snapshot();
    let all = snapshot.iter_type(IMAGE).unwrap();
    all.map(|(_, o)| Placed::from_values(&o.values).unwrap())
        .collect()
}

/// Whether the drawing finds the pixels of its first image.
fn found(env: &Env) -> bool {
    let source = image::of(&env.document.snapshot()).unwrap();
    source.0.image(&images(env)[0].path).is_some()
}

fn opened(session: &Env, path: &str) -> Env {
    let mut other = Env::new();
    other.session = session.session.clone();
    other.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    other
}

#[test]
fn an_image_is_placed_in_its_size_and_every_format_is_read() {
    for name in ["a.png", "a.jpg", "a.tif", "a.bmp"] {
        let mut env = drawing();
        let path = photo(&env, name);
        let params = json!({"path": path, "points": [[10.0, 20.0]], "scale": [2.0, 1.0],
            "rotation": std::f64::consts::FRAC_PI_2});
        env.run(ATTACH, params);
        let placed = &images(&env)[0];
        // 96 pixels are an inch wide; the scale doubles it, and the turn puts it upright.
        assert!(placed.width.x.abs() < 1e-9 && (placed.width.y - 50.8).abs() < 1e-9);
        assert!((placed.height.x + 12.7).abs() < 1e-9 && placed.height.y.abs() < 1e-9);
        assert!(found(&env), "{name}");
    }
    let mut env = drawing();
    std::fs::write(env.path("no.png"), b"not an image").unwrap();
    let params = json!({"path": env.path("no.png"), "points": [[0.0, 0.0]]});
    assert_eq!(fail(&mut env, ATTACH, params), "db.cmd.image_unreadable");
    assert!(images(&env).is_empty());
}

#[test]
fn a_clip_stays_inside_the_image_and_can_be_taken_back() {
    let mut env = drawing();
    let path = photo(&env, "a.png");
    let id = attach(&mut env, &path);
    let clip = "draftbuilder.image.clip";
    env.run(
        clip,
        json!({"object": id, "points": [[0.0, 25.0], [20.0, 90.0]]}),
    );
    let bounds = images(&env)[0].boundary.bounding_box();
    let [low, high] = [bounds.min(), bounds.max()];
    assert!((low.x - 10.0).abs() < 1e-9 && (low.y - 25.0).abs() < 1e-9);
    assert!((high.x - 20.0).abs() < 1e-9 && (high.y - 32.7).abs() < 1e-9);
    // Outside the image nothing is left to show.
    let outside = json!({"object": id, "points": [[100.0, 0.0], [120.0, 90.0]]});
    assert_eq!(fail(&mut env, clip, outside), "db.cmd.value_invalid");
    env.run(clip, json!({"object": id}));
    assert!(images(&env)[0].is_whole());
}

#[test]
fn a_corner_moves_the_image_as_a_whole_and_its_edge_is_no_curve_to_edit() {
    let mut env = drawing();
    let path = photo(&env, "a.png");
    let id = attach(&mut env, &path);
    let grip = json!({"objects": [id], "grip": [10.0, 20.0], "to": [0.0, 0.0]});
    env.run("draftbuilder.modify.grip", grip);
    let window = json!({"first": [-1.0, -1.0], "second": [5.0, 5.0], "displacement": [3.0, 4.0]});
    env.run("draftbuilder.modify.stretch", window);
    let image = &images(&env)[0];
    assert!((image.position.x - 3.0).abs() < 1e-9 && (image.position.y - 4.0).abs() < 1e-9);
    assert!(image.is_whole());
    let explode = json!({"objects": [id]});
    assert!(env.invoke("draftbuilder.modify.explode", explode).is_err());
}

#[test]
fn the_look_and_the_frames_change() {
    let mut env = drawing();
    let path = photo(&env, "a.png");
    let id = attach(&mut env, &path);
    let adjust = "draftbuilder.image.adjust";
    env.run(
        adjust,
        json!({"objects": [id], "fade": 40, "transparent": true}),
    );
    let now = images(&env)[0].adjust;
    assert_eq!((now.fade, now.transparent, now.brightness), (40, true, 50));
    assert_eq!(
        fail(&mut env, adjust, json!({"objects": [id], "contrast": 101})),
        "cmd.params.invalid"
    );
    env.run("draftbuilder.image.frame", json!({"shown": false}));
    // A new image follows the setting of the drawing.
    attach(&mut env, &path);
    let snapshot = env.document.snapshot();
    for (_, image) in snapshot.iter_type(IMAGE).unwrap() {
        assert_eq!(
            image.values[field::FRAME],
            Some(arc_doc::Value::Bool(false))
        );
    }
}

#[test]
fn a_saved_drawing_names_the_image_from_its_folder_and_finds_it_there() {
    let mut env = drawing();
    std::fs::create_dir(env.path("photos")).unwrap();
    let path = photo(&env, "photos/a.png");
    attach(&mut env, &path);
    let file = env.path("plan.dxf");
    env.run(SAVE, json!({"path": file}));
    let again = opened(&env, &file);
    assert_eq!(images(&again)[0].path.replace('\\', "/"), "photos/a.png");
    assert!(found(&again));

    // The same file read by a session that may not read the photo.
    let stranger = Env::new();
    std::fs::copy(&file, stranger.path("plan.dxf")).unwrap();
    let other = opened(&stranger, &stranger.path("plan.dxf"));
    assert!(!found(&other));
}

#[test]
fn a_copy_in_another_drawing_and_a_reference_find_the_image() {
    let mut env = drawing();
    let path = photo(&env, "a.png");
    attach(&mut env, &path);
    let file = env.path("plan.dxf");
    env.run(SAVE, json!({"path": file}));
    let mut source = opened(&env, &file);
    let snapshot = source.document.snapshot();
    let (_, image) = snapshot.iter_type(IMAGE).unwrap().next().unwrap();
    let id = image.id.to_string();
    source.run("draftbuilder.clipboard.copy", json!({"objects": [id]}));
    let mut target = drawing();
    target.run("draftbuilder.clipboard.paste_original", json!({}));
    assert!(found(&target));

    let mut host = drawing();
    host.session = env.session.clone();
    host.run(
        "draftbuilder.xref.attach",
        json!({"path": file, "points": [[0.0, 0.0]]}),
    );
    let images = image::of(&host.document.snapshot()).unwrap();
    assert!(images.0.image("a.png").is_some());
}

#[test]
fn a_plot_holds_the_pixels() {
    let mut env = drawing();
    let path = photo(&env, "a.png");
    attach(&mut env, &path);
    let out = env.path("plan.svg");
    env.run("draftbuilder.plot.file", json!({"path": out}));
    let svg = std::fs::read_to_string(out).unwrap();
    assert!(svg.contains("data:image/png;base64,"));
}
