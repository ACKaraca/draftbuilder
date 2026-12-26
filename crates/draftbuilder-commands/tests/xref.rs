//! External references: another drawing shown in this one, its state, its path in a saved file, and the
//! block it becomes.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_doc::link::LINK_TYPE;
use arc_draft::display::{DisplayOptions, Lists, Shape, space_list_with_links};
use arc_draft::types::{BLOCK_REF, EXTERNAL_REF};
use common::Env;
use draftbuilder_commands::links;
use serde_json::{Value, json};

const ATTACH: &str = "draftbuilder.xref.attach";
const MANAGE: &str = "draftbuilder.xref.manage";

fn drawing(unit: &str) -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": unit}));
    env
}

fn circle(env: &mut Env, center: [f64; 2], radius: f64) -> Value {
    let shape = json!({"mode": "center", "center": center, "radius": radius});
    env.run("draftbuilder.draw.circle", json!({"shape": shape}))["ids"][0].clone()
}

fn save(env: &mut Env, path: &str) {
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
}

/// Writes `name` in the folder of `env`: a drawing in centimeters with a circle.
fn site(env: &Env, name: &str, center: [f64; 2]) -> String {
    let mut other = drawing("centimeter");
    circle(&mut other, center, 1.0);
    let path = env.path(name);
    let written = other.path("out.dxf");
    save(&mut other, &written);
    std::fs::copy(written, &path).unwrap();
    path
}

/// The left, bottom, right and top of what the model space shows; `None` when it shows nothing.
fn shown(env: &Env) -> Option<[f64; 4]> {
    let snapshot = env.document.snapshot();
    let list = space_list_with_links(
        &snapshot,
        Lists::Direct,
        links::of(&snapshot).as_ref(),
        env.space(),
        &DisplayOptions::default(),
    )
    .unwrap();
    let strokes = list.primitives.iter().filter_map(|p| match &p.shape {
        Shape::Stroke { curve, .. } => curve.bounding_box(),
        _ => None,
    });
    let bounds = strokes.reduce(|a, b| a.union(&b))?;
    let [low, high] = [bounds.min(), bounds.max()];
    Some([low.x, low.y, high.x, high.y].map(|v| (v * 1e6).round() / 1e6))
}

fn count(env: &Env, key: &str) -> usize {
    env.document.snapshot().iter_type(key).unwrap().count()
}

fn manage(env: &mut Env, action: &str) -> Value {
    env.run(MANAGE, json!({"action": action}))["references"].clone()
}

fn reopened(env: &Env, path: &str) -> Env {
    let mut other = Env::new();
    other.session = env.session.clone();
    other.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    other
}

#[test]
fn an_attached_drawing_is_shown_and_follows_its_file_on_reload() {
    let mut env = drawing("millimeter");
    let path = site(&env, "site.dxf", [2.0, 0.0]);
    env.run(ATTACH, json!({"path": path, "points": [[100.0, 0.0]]}));
    // Centimeters in a drawing in millimeters.
    let first = Some([110.0, -10.0, 130.0, 10.0]);
    assert_eq!(shown(&env), first);
    // A second placement uses the reference that is there.
    env.run(ATTACH, json!({"path": path, "points": [[200.0, 0.0]]}));
    assert_eq!((count(&env, LINK_TYPE), count(&env, EXTERNAL_REF)), (1, 2));
    env.document.undo().wait().unwrap();

    site(&env, "site.dxf", [2.0, 100.0]);
    assert_eq!(shown(&env), first);
    assert_eq!(manage(&mut env, "list")[0]["status"], "changed");
    assert_eq!(manage(&mut env, "reload")[0]["status"], "loaded");
    assert_eq!(shown(&env), Some([110.0, 990.0, 130.0, 1010.0]));

    assert_eq!(manage(&mut env, "unload")[0]["status"], "unloaded");
    assert_eq!(shown(&env), None);
    env.document.undo().wait().unwrap();
    assert!(shown(&env).is_some());

    assert_eq!(manage(&mut env, "detach"), json!([]));
    assert_eq!((count(&env, LINK_TYPE), count(&env, EXTERNAL_REF)), (0, 0));
    env.document.undo().wait().unwrap();
    assert!(shown(&env).is_some());
}

#[test]
fn a_reference_is_saved_with_a_path_from_the_drawing_and_found_again() {
    let mut env = drawing("centimeter");
    std::fs::create_dir(env.path("parts")).unwrap();
    let path = site(&env, "parts/site.dxf", [5.0, 0.0]);
    env.run(ATTACH, json!({"path": path, "points": [[0.0, 0.0]]}));
    let host = env.path("host.dxf");
    save(&mut env, &host);
    let text = std::fs::read_to_string(&host).unwrap();
    assert!(text.contains("parts\\site.dxf"), "{text}");
    assert!(!text.contains(env.dir.to_str().unwrap()));

    let mut again = reopened(&env, &host);
    assert_eq!(shown(&again), Some([4.0, -1.0, 6.0, 1.0]));
    let listed = manage(&mut again, "list");
    assert_eq!(listed[0]["name"], "site");
    assert_eq!(listed[0]["path"], "parts\\site.dxf");
    // In another folder the path changes with the drawing.
    let deep = env.path("parts/copy.dxf");
    save(&mut again, &deep);
    assert_eq!(shown(&reopened(&env, &deep)), Some([4.0, -1.0, 6.0, 1.0]));

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&deep).unwrap();
    let mut without = reopened(&env, &host);
    assert_eq!(shown(&without), None);
    assert_eq!(manage(&mut without, "list")[0]["status"], "not_found");
    // Nothing is lost: the reference is written again as it was.
    save(&mut without, &host);
    let text = std::fs::read_to_string(&host).unwrap();
    assert!(text.contains("parts\\site.dxf"));
}

#[test]
fn a_drawing_that_refers_to_itself_and_to_others_is_shown_once_each() {
    let mut env = drawing("centimeter");
    let site = site(&env, "site.dxf", [5.0, 0.0]);
    let middle = env.path("middle.dxf");
    env.run(ATTACH, json!({"path": site, "points": [[0.0, 10.0]]}));
    save(&mut env, &middle);
    // The middle drawing refers to itself too.
    env.run(ATTACH, json!({"path": middle, "points": [[0.0, 100.0]]}));
    save(&mut env, &middle);
    let mut host = drawing("centimeter");
    host.session = env.session.clone();
    host.run(ATTACH, json!({"path": middle, "points": [[1.0, 0.0]]}));
    let bounds = shown(&host).unwrap();
    assert_eq!(bounds[..2], [5.0, 9.0]);
    // An overlay of the middle drawing is not shown in the host.
    let mut env = drawing("centimeter");
    env.session = host.session.clone();
    env.run(
        ATTACH,
        json!({"path": site, "points": [[0.0, 10.0]], "overlay": true}),
    );
    save(&mut env, &middle);
    assert!(shown(&env).is_some());
    manage(&mut host, "reload");
    assert_eq!(shown(&host), None);
}

#[test]
fn a_bound_reference_is_a_block_that_needs_no_file() {
    let mut env = drawing("millimeter");
    let path = site(&env, "site.dxf", [2.0, 0.0]);
    env.run(
        ATTACH,
        json!({"path": path, "points": [[100.0, 0.0], [200.0, 0.0]], "scale": [2.0, 2.0]}),
    );
    let before = shown(&env);
    assert_eq!(manage(&mut env, "bind"), json!([]));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(shown(&env), before);
    assert_eq!((count(&env, EXTERNAL_REF), count(&env, BLOCK_REF)), (0, 2));
}

#[test]
fn files_outside_the_folders_of_the_session_are_not_read() {
    let mut env = drawing("millimeter");
    let other = Env::new();
    let outside = site(&other, "site.dxf", [2.0, 0.0]);
    let error = env.invoke(ATTACH, json!({"path": outside, "points": [[0.0, 0.0]]}));
    assert_eq!(error.unwrap_err().code(), "cmd.path.outside_roots");

    // A drawing that names such a file opens, and the file is not read.
    let inside = site(&env, "site.dxf", [2.0, 0.0]);
    env.run(ATTACH, json!({"path": inside, "points": [[0.0, 0.0]]}));
    let host = env.path("host.dxf");
    save(&mut env, &host);
    let text = std::fs::read_to_string(&host).unwrap();
    std::fs::write(&host, text.replace("\nsite.dxf", &format!("\n{outside}"))).unwrap();
    std::fs::remove_file(inside).unwrap();
    let mut again = reopened(&env, &host);
    assert_eq!(shown(&again), None);
    assert_eq!(manage(&mut again, "list")[0]["status"], "unreadable");
    // A person who opens the drawing sees it.
    let drawn = draftbuilder_commands::open_document(
        std::path::Path::new(&host),
        arc_doc::DocumentConfig::default(),
        &env.session,
    )
    .unwrap();
    again.document = drawn;
    assert!(shown(&again).is_some());

    let names = json!({"action": "unload", "names": ["nothing"]});
    let error = env.invoke(MANAGE, names).unwrap_err();
    assert_eq!(error.code(), "db.cmd.xref_unknown");
}
