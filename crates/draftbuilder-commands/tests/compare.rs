//! COMPARE: what differs between the open drawing and a drawing file.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use common::Env;
use serde_json::{Value, json};

const COMPARE: &str = "draftbuilder.drawing.compare";
const SAVE: &str = "draftbuilder.drawing.save_dxf";

fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env
}

fn line(env: &mut Env, from: [f64; 2], to: [f64; 2]) -> Value {
    let params = json!({"points": [from, to]});
    env.run("draftbuilder.draw.line", params)["ids"][0].clone()
}

fn circle(env: &mut Env, center: [f64; 2]) -> Value {
    let shape = json!({"mode": "center", "center": center, "radius": 1.0});
    env.run("draftbuilder.draw.circle", json!({"shape": shape}))["ids"][0].clone()
}

fn counts(result: &Value) -> [u64; 4] {
    ["added", "removed", "modified", "same"].map(|key| result[key].as_u64().unwrap())
}

/// The class, the type and the changed properties of each difference.
fn told(result: &Value) -> Vec<(String, String, Vec<String>)> {
    let list = result["differences"].as_array().unwrap();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    list.iter()
        .map(|d| {
            let changes = d["changes"].as_array().unwrap().iter();
            let changes = changes.map(|c| text(&c["property"])).collect();
            (text(&d["class"]), text(&d["kind"]), changes)
        })
        .collect()
}

#[test]
fn an_earlier_copy_shows_what_was_added_removed_and_changed() {
    let mut env = drawing();
    let kept = line(&mut env, [0.0, 0.0], [10.0, 0.0]);
    let moved = line(&mut env, [0.0, 5.0], [10.0, 5.0]);
    let gone = circle(&mut env, [50.0, 0.0]);
    let path = env.path("old.dxf");
    env.run(SAVE, json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        counts(&env.run(COMPARE, json!({"path": path}))),
        [0, 0, 0, 3]
    );

    env.run(
        "draftbuilder.property.change",
        json!({"objects": [kept], "color": 1}),
    );
    env.run(
        "draftbuilder.modify.move",
        json!({"objects": [moved], "displacement": [0.0, 1.0]}),
    );
    env.run("draftbuilder.modify.erase", json!({"objects": [gone]}));
    circle(&mut env, [80.0, 0.0]);
    let revision = env.document.snapshot().revision();
    let result = env.run(COMPARE, json!({"path": path, "outlines": true}));
    assert_eq!(counts(&result), [1, 1, 2, 0]);
    let mut found = told(&result);
    found.sort();
    let of = |class: &str, kind: &str, changes: &[&str]| {
        let changes = changes.iter().map(|c| (*c).to_owned()).collect();
        (class.to_owned(), kind.to_owned(), changes)
    };
    assert_eq!(
        found,
        [
            of("added", "circle", &[]),
            of("modified", "line", &["color"]),
            of("modified", "line", &["geometry"]),
            of("removed", "circle", &[]),
        ]
    );
    let list = result["differences"].as_array().unwrap();
    let recolored = list.iter().find(|d| d["id"] == kept).unwrap();
    assert_eq!(recolored["changes"][0]["old"], "by_layer");
    assert_eq!(recolored["changes"][0]["new"], "1");
    let shifted = list.iter().find(|d| d["id"] == moved).unwrap();
    assert_eq!(shifted["outline"], json!([[[0.0, 6.0], [10.0, 6.0]]]));
    assert_eq!(shifted["old_outline"], json!([[[0.0, 5.0], [10.0, 5.0]]]));
    let removed = list.iter().find(|d| d["class"] == "removed").unwrap();
    assert_eq!(removed["id"], Value::Null);
    assert_eq!(removed["outline"], json!([]));
    assert!(!removed["old_outline"].as_array().unwrap().is_empty());
    // Neither drawing changed.
    assert_eq!(env.document.snapshot().revision(), revision);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn drawings_without_a_common_origin_are_matched_by_shape() {
    let mut other = drawing();
    circle(&mut other, [5.0, 5.0]);
    line(&mut other, [0.0, 0.0], [10.0, 0.0]);
    line(&mut other, [0.0, 0.0], [0.0, 10.0]);
    let path = other.path("other.dxf");
    other.run(SAVE, json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();

    let mut env = drawing();
    let path = env.write("other.dxf", &bytes);
    line(&mut env, [0.0, 0.0], [10.0, 0.000_5]);
    circle(&mut env, [5.0, 5.0]);
    let exact = env.run(COMPARE, json!({"path": path}));
    assert_eq!(counts(&exact), [1, 2, 0, 1]);
    let coarse = env.run(COMPARE, json!({"path": path, "tolerance": 0.001}));
    assert_eq!(counts(&coarse), [0, 1, 0, 2]);
    let refused = env.invoke(COMPARE, json!({"path": path, "tolerance": -1.0}));
    assert_eq!(refused.unwrap_err().code(), "db.cmd.value_invalid");
}

#[test]
fn a_changed_block_marks_its_references_and_layouts_are_compared_by_name() {
    let mut env = drawing();
    let id = circle(&mut env, [0.0, 0.0]);
    let define = "draftbuilder.block.define";
    env.run(
        define,
        json!({"name": "Mark", "objects": [id], "base": [0.0, 0.0], "sources": "delete"}),
    );
    let insert = "draftbuilder.block.insert";
    env.run(insert, json!({"name": "Mark", "points": [[20.0, 0.0]]}));
    let path = env.path("old.dxf");
    env.run(SAVE, json!({"path": path}));
    let id = line(&mut env, [0.0, 0.0], [3.0, 0.0]);
    env.run(
        define,
        json!({"name": "Mark", "objects": [id], "base": [0.0, 0.0], "sources": "delete",
            "redefine": true}),
    );
    for action in ["new", "set"] {
        let operation = json!({"action": action, "name": "Sheet"});
        env.run("draftbuilder.layout.edit", json!({"operation": operation}));
    }
    circle(&mut env, [100.0, 100.0]);
    let result = env.run(COMPARE, json!({"path": path}));
    let modified = result["differences"].as_array().unwrap().iter();
    let modified: Vec<&Value> = modified.filter(|d| d["class"] == "modified").collect();
    assert_eq!(modified.len(), 1);
    assert_eq!(modified[0]["kind"], "block_ref");
    assert_eq!(modified[0]["changes"][0]["property"], "geometry");
    let added = result["differences"].as_array().unwrap().iter();
    let sheets: Vec<&Value> = added.filter(|d| d["class"] == "added").collect();
    assert!(sheets.iter().all(|d| d["layout"] == "Sheet"), "{sheets:?}");
    assert!(!sheets.is_empty());
}
