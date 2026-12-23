//! The block commands: definition, redefinition, insertion, the way back through EXPLODE, undo and redo
//! of the exact content, the typed forms, the round trip through DXF, and what they refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::ObjectId;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::dimension::DIMENSION;
use arc_draft::display::DisplayOptions;
use arc_draft::hatch::{HATCH, resolve};
use arc_draft::types::{BLOCK, BLOCK_REF, CIRCLE, ENTITIES, entity};
use common::{Env, owner_of};
use serde_json::{Value, json};

fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env.session.units = vec![
        *arc_base::Unit::by_name("millimeter").unwrap(),
        *arc_base::Unit::by_name("degree").unwrap(),
    ];
    env
}

type Content = (Option<ObjectId>, Vec<Option<Stored>>);

/// Every entity and block definition with its owner and its stored values, by identifier.
fn state(snapshot: &Snapshot) -> BTreeMap<ObjectId, Content> {
    ENTITIES
        .iter()
        .chain(&[BLOCK])
        .flat_map(|key| snapshot.iter_type(key).unwrap())
        .map(|(_, object)| (object.id, (object.header.owner, object.values.clone())))
        .collect()
}

/// Runs the command, then checks that undo restores the state before it and redo the state after.
fn run_and_replay(env: &mut Env, command: &str, params: Value) -> Value {
    let before = state(&env.document.snapshot());
    let result = env.run(command, params);
    let after = state(&env.document.snapshot());
    assert_ne!(before, after, "{command} changed nothing");
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(state(&env.document.snapshot()), before, "undo of {command}");
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(state(&env.document.snapshot()), after, "redo of {command}");
    result
}

fn type_lines(env: &Env, lines: &[&str]) {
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
    assert!(matches!(last, Some(Submitted::Ran(_))), "{last:?}");
}

fn draw(env: &mut Env, command: &str, params: Value) -> String {
    let created = env.run(&format!("draftbuilder.draw.{command}"), params);
    created["ids"][0].as_str().unwrap().to_owned()
}

fn circle(env: &mut Env, center: [f64; 2], radius: f64) -> String {
    let shape = json!({"mode": "center", "center": center, "radius": radius});
    draw(env, "circle", json!({"shape": shape}))
}

/// The entities of the kind that `owner` holds.
fn held(env: &Env, key: &str, owner: ObjectId) -> Vec<ObjectId> {
    let snapshot = env.document.snapshot();
    let all = snapshot.iter_type(key).unwrap();
    all.filter(|(_, o)| o.header.owner == Some(owner))
        .map(|(_, o)| o.id)
        .collect()
}

fn id_of(value: &Value) -> ObjectId {
    value.as_str().unwrap().parse().unwrap()
}

fn position(env: &Env, id: ObjectId) -> [f64; 2] {
    let snapshot = env.document.snapshot();
    let object = snapshot.get(snapshot.resolve(id).unwrap()).unwrap();
    match object.values[entity::REF_POSITION] {
        Some(Stored::Point2(p)) => [p.x, p.y],
        _ => panic!("no position"),
    }
}

/// The area a hatch fills now, and whether it follows its boundary.
fn area(env: &Env, id: ObjectId) -> (f64, bool) {
    let snapshot = env.document.snapshot();
    let found = resolve(&snapshot, id, &DisplayOptions::default()).unwrap();
    let parts = found.region.parts().iter();
    let area = parts.map(|p| p.outer().signed_area().abs()).sum();
    (area, found.associated)
}

const DEFINE: &str = "draftbuilder.block.define";
const INSERT: &str = "draftbuilder.block.insert";
const PI: f64 = std::f64::consts::PI;

#[test]
fn the_sources_are_converted_kept_or_deleted() {
    let mut env = drawing();
    let space = env.space();
    let ring = circle(&mut env, [10.0, 0.0], 5.0);
    let mut params = json!({"name": "Post", "objects": [ring], "base": [10.0, 0.0]});
    let made = run_and_replay(&mut env, DEFINE, params.clone());
    let block = id_of(&made["block"]);
    assert_eq!(
        owner_of(&env.document.snapshot(), id_of(&json!(ring))),
        Some(block)
    );
    let reference = id_of(&made["reference"]);
    assert_eq!(position(&env, reference), [10.0, 0.0]);

    let ring = circle(&mut env, [20.0, 0.0], 3.0);
    params = json!({"name": "Kept", "objects": [ring], "base": [0.0, 0.0], "sources": "keep"});
    let kept = run_and_replay(&mut env, DEFINE, params);
    assert_eq!(kept["reference"], Value::Null);
    assert_eq!(held(&env, CIRCLE, space), [id_of(&json!(ring))]);
    assert_eq!(held(&env, CIRCLE, id_of(&kept["block"])).len(), 1);

    params = json!({"name": "Gone", "objects": [ring], "base": [0.0, 0.0], "sources": "delete"});
    run_and_replay(&mut env, DEFINE, params);
    assert!(held(&env, CIRCLE, space).is_empty());
    assert_eq!(held(&env, BLOCK_REF, space), [reference]);
}

#[test]
fn a_new_definition_changes_every_reference() {
    let mut env = drawing();
    let ring = circle(&mut env, [0.0, 0.0], 5.0);
    let first = json!({"name": "Post", "objects": [ring], "base": [0.0, 0.0]});
    let block = id_of(&env.run(DEFINE, first)["block"]);
    env.run(
        INSERT,
        json!({"name": "POST", "points": [[50.0, 0.0], [90.0, 0.0]]}),
    );
    let big = circle(&mut env, [0.0, 50.0], 9.0);
    let again = json!({"name": "post", "objects": [big], "base": [0.0, 50.0]});
    let error = env.invoke(DEFINE, again.clone()).unwrap_err();
    assert_eq!(error.code(), "db.cmd.block_exists");
    let mut again = again;
    again["redefine"] = json!(true);
    again["sources"] = json!("delete");
    let made = run_and_replay(&mut env, DEFINE, again);
    assert_eq!(id_of(&made["block"]), block);
    assert_eq!(held(&env, CIRCLE, block), [id_of(&json!(big))]);
    let space = env.space();
    assert_eq!(held(&env, BLOCK_REF, space).len(), 3);

    // A block cannot hold itself.
    let inside = held(&env, BLOCK_REF, space)[0].to_string();
    let cycle = json!({"name": "Post", "objects": [inside], "base": [0.0, 0.0], "redefine": true});
    let before = state(&env.document.snapshot());
    assert!(env.invoke(DEFINE, cycle).is_err());
    assert_eq!(state(&env.document.snapshot()), before);
}

#[test]
fn hatches_and_dimensions_stay_with_what_they_refer_to() {
    let mut env = drawing();
    let space = env.space();
    let ring = circle(&mut env, [0.0, 0.0], 10.0);
    let area_at = json!({"mode": "points", "points": [[1.0, 1.0]]});
    let fill = json!({"area": area_at, "fill": {"mode": "lines", "spacing": 2.0}});
    let hatch = env.run("draftbuilder.hatch.create", fill)["ids"][0].clone();
    env.run(
        "draftbuilder.dimension.diameter",
        json!({"object": ring, "line": [20.0, 0.0]}),
    );
    let params = json!({"name": "Disc", "objects": [ring, hatch], "base": [0.0, 0.0]});
    let made = run_and_replay(&mut env, DEFINE, params);
    // The dimension stays outside, free of the circle; the hatch follows the circle inside.
    assert_eq!(held(&env, DIMENSION, space).len(), 1);
    let (size, follows) = area(&env, id_of(&hatch));
    assert!((size - 100.0 * PI).abs() < 1e-6 && follows);

    let insert =
        json!({"name": "Disc", "points": [[100.0, 0.0]], "scale": [2.0, 2.0], "rotation": 0.5});
    let placed = run_and_replay(&mut env, INSERT, insert)["ids"][0].clone();
    let explode = json!({"objects": [placed]});
    run_and_replay(&mut env, "draftbuilder.modify.explode", explode);
    let hatches = held(&env, HATCH, space);
    let (size, follows) = area(&env, hatches[0]);
    assert!((size - 400.0 * PI).abs() < 1e-6 && follows);
    assert_eq!(held(&env, HATCH, id_of(&made["block"])).len(), 1);
}

#[test]
fn blocks_survive_a_save_to_dxf_and_an_open() {
    let mut env = drawing();
    let ring = circle(&mut env, [10.0, 0.0], 5.0);
    env.run(
        DEFINE,
        json!({"name": "Post", "objects": [ring], "base": [10.0, 0.0]}),
    );
    let insert =
        json!({"name": "Post", "points": [[50.0, 7.0]], "scale": [-1.0, 2.0], "rotation": 0.5});
    env.run(INSERT, insert);
    let path = env.path("block.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("block.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    let refs = |env: &Env| -> Vec<Vec<Option<Stored>>> {
        let space = env.space();
        let snapshot = env.document.snapshot();
        let mut all: Vec<_> = held(env, BLOCK_REF, space)
            .into_iter()
            .map(|id| {
                let values = &snapshot.get(snapshot.resolve(id).unwrap()).unwrap().values;
                values[entity::REF_POSITION..=entity::REF_ROTATION].to_vec()
            })
            .collect();
        all.sort_by_key(|v| format!("{v:?}"));
        all
    };
    assert_eq!(refs(&read).len(), 2);
    assert_eq!(refs(&read), refs(&env));
    read.run(INSERT, json!({"name": "Post", "points": [[0.0, 0.0]]}));
}

#[test]
fn the_typed_forms_define_redefine_and_insert() {
    let mut env = drawing();
    let space = env.space();
    let ring = circle(&mut env, [0.0, 0.0], 5.0);
    type_lines(&env, &["BLOCK", "Post", "0,0", &ring]);
    type_lines(
        &env,
        &["INSERT", "", "scale", "2", "rotation", "90", "30,0"],
    );
    type_lines(&env, &["I", "Post", "repeat", "60,0", "90,0", ""]);
    assert_eq!(held(&env, BLOCK_REF, space).len(), 4);
    let ring = circle(&mut env, [0.0, 80.0], 5.0);
    // No asks for another name; yes replaces the content.
    type_lines(&env, &["B", "Post", "no", "Other", "keep", "0,80", &ring]);
    type_lines(&env, &["B", "Post", "yes", "delete", "0,80", &ring]);
    assert_eq!(env.document.snapshot().iter_type(BLOCK).unwrap().count(), 2);
    assert!(held(&env, CIRCLE, space).is_empty());
}

#[test]
fn refused_values_change_nothing() {
    let mut env = drawing();
    let ring = circle(&mut env, [0.0, 0.0], 5.0);
    env.run(
        DEFINE,
        json!({"name": "Post", "objects": [ring], "base": [0.0, 0.0]}),
    );
    let before = state(&env.document.snapshot());
    let at = json!([[0.0, 0.0]]);
    for (command, params, code) in [
        (
            DEFINE,
            json!({"name": "A", "objects": [ring], "base": [0.0, 0.0]}),
            "db.cmd.value_invalid",
        ),
        (
            DEFINE,
            json!({"name": "*A", "objects": [ring], "base": [0.0, 0.0]}),
            "db.cmd.name_invalid",
        ),
        (
            INSERT,
            json!({"name": "None", "points": at}),
            "db.cmd.block_unknown",
        ),
        (
            INSERT,
            json!({"name": "Post", "points": at, "scale": [1.0, 0.0]}),
            "db.cmd.value_invalid",
        ),
        (
            INSERT,
            json!({"name": "Post", "points": at, "attributes": {"TAG": "x"}}),
            "draft.block.attribute_unknown",
        ),
    ] {
        let error = env.invoke(command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
        assert_eq!(
            state(&env.document.snapshot()),
            before,
            "{command} {params}"
        );
    }
}
