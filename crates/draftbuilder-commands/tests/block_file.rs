//! Blocks and files: a drawing file as a block, and a block, objects or the drawing written to a file.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_doc::Value as Stored;
use arc_draft::display::{DisplayOptions, Lists, Shape, space_list};
use arc_draft::types::{BLOCK, BLOCK_REF, CIRCLE, LAYER, LINE, entity};
use common::{Env, name_of};
use serde_json::{Value, json};

const INSERT: &str = "draftbuilder.block.insert_file";
const WRITE: &str = "draftbuilder.block.write";

fn drawing(unit: &str) -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": unit}));
    env
}

fn circle(env: &mut Env, center: [f64; 2]) -> Value {
    let shape = json!({"mode": "center", "center": center, "radius": 1.0});
    env.run("draftbuilder.draw.circle", json!({"shape": shape}))["ids"][0].clone()
}

fn define(env: &mut Env, name: &str, center: [f64; 2]) {
    let id = circle(env, center);
    env.run(
        "draftbuilder.block.define",
        json!({"name": name, "objects": [id], "base": center, "sources": "delete"}),
    );
}

fn count(env: &Env, key: &str) -> usize {
    env.document.snapshot().iter_type(key).unwrap().count()
}

fn names(env: &Env, key: &str) -> Vec<String> {
    let snapshot = env.document.snapshot();
    let mut out: Vec<String> = snapshot
        .iter_type(key)
        .unwrap()
        .map(|(_, o)| name_of(&snapshot, o.id).unwrap())
        .collect();
    out.sort();
    out
}

/// The left, bottom, right and top of what the model space shows, in drawing units.
fn shown(env: &Env) -> [f64; 4] {
    let snapshot = env.document.snapshot();
    let list = space_list(
        &snapshot,
        Lists::Direct,
        env.space(),
        &DisplayOptions::default(),
    )
    .unwrap();
    let strokes = list.primitives.iter().filter_map(|p| match &p.shape {
        Shape::Stroke { curve, .. } => curve.bounding_box(),
        _ => None,
    });
    let bounds = strokes.reduce(|a, b| a.union(&b)).unwrap();
    [
        bounds.min().x,
        bounds.min().y,
        bounds.max().x,
        bounds.max().y,
    ]
    .map(|v| (v * 1e6).round() / 1e6)
}

#[test]
fn objects_written_to_a_file_come_back_as_a_block_at_the_base_point() {
    let mut env = drawing("centimeter");
    env.run("draftbuilder.layer.create", json!({"name": "Walls"}));
    env.run("draftbuilder.layer.create", json!({"name": "Unused"}));
    let id = circle(&mut env, [10.0, 5.0]);
    circle(&mut env, [50.0, 50.0]);
    let path = env.path("door.dxf");
    let result = env.run(
        WRITE,
        json!({"path": path, "objects": [id], "base": [10.0, 5.0]}),
    );
    assert_eq!(result["entities"], 1);
    assert_eq!(count(&env, CIRCLE), 2, "the drawing keeps its objects");

    // The file is in centimeters and the drawing in millimeters.
    let bytes = std::fs::read(&path).unwrap();
    let mut other = drawing("millimeter");
    let path = other.write("door.dxf", &bytes);
    let result = other.run(INSERT, json!({"path": path, "points": [[100.0, 0.0]]}));
    assert_eq!(result["name"], "door");
    assert_eq!(
        (&result["read"], &result["objects"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(shown(&other), [90.0, -10.0, 110.0, 10.0]);
    assert!(!names(&other, LAYER).contains(&"Unused".to_owned()));

    // The name is in the drawing: the file is not read again, unless the block gets its content.
    let again = other.run(INSERT, json!({"path": path, "points": [[0.0, 0.0]]}));
    assert_eq!(again["read"], false);
    assert_eq!((count(&other, BLOCK), count(&other, BLOCK_REF)), (1, 2));
    other.document.undo().wait().unwrap();
    other.document.undo().wait().unwrap();
    assert_eq!((count(&other, BLOCK), count(&other, BLOCK_REF)), (0, 0));
}

#[test]
fn a_redefinition_changes_the_references_and_keeps_the_block() {
    let mut env = drawing("millimeter");
    define(&mut env, "door", [0.0, 0.0]);
    env.run(
        "draftbuilder.block.insert",
        json!({"name": "door", "points": [[0.0, 0.0]]}),
    );
    let mut source = drawing("millimeter");
    source.run(
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [7.0, 0.0]]}),
    );
    let path = source.path("door.dxf");
    source.run(WRITE, json!({"path": path}));
    let path = env.write("door.dxf", &std::fs::read(&path).unwrap());
    let params = json!({"path": path, "points": [[20.0, 0.0]], "redefine": true});
    let result = env.run(INSERT, params);
    assert_eq!(result["read"], true);
    assert_eq!(
        (count(&env, BLOCK), count(&env, CIRCLE), count(&env, LINE)),
        (1, 0, 1)
    );
    assert_eq!(shown(&env), [0.0, 0.0, 27.0, 0.0]);
}

#[test]
fn a_block_with_attributes_and_nested_blocks_survives_the_file() {
    let mut env = drawing("millimeter");
    define(&mut env, "Handle", [1.0, 1.0]);
    let handle = env.run(
        "draftbuilder.block.insert",
        json!({"name": "Handle", "points": [[3.0, 3.0]]}),
    )["ids"][0]
        .clone();
    env.run(
        "draftbuilder.block.define",
        json!({"name": "Door", "objects": [handle], "base": [3.0, 3.0], "sources": "delete"}),
    );
    let door = env.run(
        "draftbuilder.block.insert",
        json!({"name": "Door", "points": [[3.0, 3.0]]}),
    )["ids"][0]
        .clone();
    env.run(
        "draftbuilder.block.attribute_define",
        json!({"object": door, "tag": "NO", "prompt": "Number", "default": "7", "position": [3.0, 5.0], "height": 1.0}),
    );
    let path = env.path("d.dxf");
    env.run(WRITE, json!({"path": path, "block": "door"}));

    let mut other = drawing("millimeter");
    let path = other.write("Door type.dxf", &std::fs::read(&path).unwrap());
    let result = other.run(
        INSERT,
        json!({"path": path, "points": [[0.0, 0.0]], "attributes": {"NO": "12"}}),
    );
    assert_eq!(names(&other, BLOCK), ["Door type", "Handle"]);
    let snapshot = other.document.snapshot();
    let id = result["ids"][0].as_str().unwrap().parse().unwrap();
    let reference = snapshot.get(snapshot.resolve(id).unwrap()).unwrap();
    let Some(Stored::Map(values)) = &reference.values[entity::REF_ATTRIBUTES] else {
        panic!("{reference:?}");
    };
    assert_eq!(values.get("NO"), Some(&Stored::String("12".to_owned())));
    assert_eq!(result["objects"], 1);

    // The file has a block of that name: the inserted one needs another.
    let params = json!({"path": path, "name": "handle", "points": [[0.0, 0.0]], "redefine": true});
    assert_eq!(
        other.invoke(INSERT, params).unwrap_err().code(),
        "db.cmd.block_in_file"
    );
}

#[test]
fn a_write_refuses_what_it_cannot_do() {
    let mut env = drawing("millimeter");
    let id = circle(&mut env, [0.0, 0.0]);
    let path = env.path("a.dxf");
    for (params, code) in [
        (
            json!({"path": path, "block": "none"}),
            "db.cmd.block_unknown",
        ),
        (
            json!({"path": path, "base": [0.0, 0.0]}),
            "db.cmd.value_invalid",
        ),
        (
            json!({"path": path, "block": "a", "objects": [id]}),
            "db.cmd.value_invalid",
        ),
        (
            json!({"path": env.path("a.dwg"), "objects": [id]}),
            "db.cmd.format_unsupported",
        ),
    ] {
        assert_eq!(env.invoke(WRITE, params).unwrap_err().code(), code);
    }
    assert!(!std::path::Path::new(&path).exists());
}
