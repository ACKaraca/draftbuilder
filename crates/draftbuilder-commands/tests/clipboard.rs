//! The clipboard commands: cut, copy and paste in one drawing and between two, with definitions, units,
//! dimensions and hatches, and what they refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_base::ObjectId;
use arc_doc::Value as Stored;
use arc_draft::dimension::{DIMENSION, points_of};
use arc_draft::display::DisplayOptions;
use arc_draft::hatch::{HATCH, resolve};
use arc_draft::types::{BLOCK, BLOCK_REF, CIRCLE, LAYER, entity};
use common::{Env, entity_count, name_of, owner_of};
use serde_json::{Value, json};

const COPY: &str = "draftbuilder.clipboard.copy";
const PASTE: &str = "draftbuilder.clipboard.paste";

fn drawing(unit: &str) -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": unit}));
    env
}

fn created(env: &mut Env, command: &str, params: Value) -> String {
    env.run(command, params)["ids"][0]
        .as_str()
        .unwrap()
        .to_owned()
}

fn circle(env: &mut Env, center: [f64; 2], radius: f64) -> String {
    let shape = json!({"mode": "center", "center": center, "radius": radius});
    created(env, "draftbuilder.draw.circle", json!({"shape": shape}))
}

/// The center and radius of the circles of the model space, in no order.
fn circles(env: &Env) -> Vec<[f64; 3]> {
    use arc_geom::Curve2;
    use arc_geom::encoding::GeomCodec;
    let snapshot = env.document.snapshot();
    let mut out: Vec<[f64; 3]> = snapshot
        .iter_type(CIRCLE)
        .unwrap()
        .filter(|(_, o)| o.header.owner == Some(env.space()))
        .map(|(_, o)| match &o.values[entity::KIND] {
            Some(Stored::Geometry(g)) => {
                match Curve2::decode(&g.0, &arc_base::Limits::DEFAULT).unwrap() {
                    Curve2::Circle(c) => [c.center().x, c.center().y, c.radius()],
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

fn near(found: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (a, b) in found.iter().flatten().zip(expected.iter().flatten()) {
        assert!((a - b).abs() < 1e-9, "{found:?} {expected:?}");
    }
}

fn count(env: &Env, key: &str) -> usize {
    env.document.snapshot().iter_type(key).unwrap().count()
}

#[test]
fn a_cut_and_its_pastes_are_steps_of_their_own() {
    let mut env = drawing("millimeter");
    let ring = circle(&mut env, [10.0, 20.0], 5.0);
    let cut = env.run("draftbuilder.clipboard.cut", json!({"objects": [ring]}));
    assert_eq!(cut, json!({"objects": 1, "base": [5.0, 15.0]}));
    assert_eq!(count(&env, CIRCLE), 0);
    env.run(PASTE, json!({"position": [100.0, 0.0]}));
    env.run("draftbuilder.clipboard.paste_original", json!({}));
    near(&circles(&env), &[[10.0, 20.0, 5.0], [105.0, 5.0, 5.0]]);
    for left in [1, 0, 1] {
        assert!(env.document.undo().wait().unwrap().value);
        assert_eq!(count(&env, CIRCLE), left);
    }
}

#[test]
fn another_drawing_gets_the_definitions_it_does_not_have() {
    let mut from = drawing("millimeter");
    from.run("core.draft.layer.create", json!({"name": "Walls"}));
    from.run("core.draft.layer.create", json!({"name": "Doors"}));
    let ring = circle(&mut from, [0.0, 0.0], 5.0);
    let layer = |env: &Env, name: &str| {
        let snapshot = env.document.snapshot();
        let mut all = snapshot.iter_type(LAYER).unwrap();
        all.find(|(_, o)| name_of(&snapshot, o.id).as_deref() == Some(name))
            .map(|(_, o)| o.id)
            .unwrap()
    };
    from.run(
        "draftbuilder.property.change",
        json!({"objects": [ring], "layer": "Walls"}),
    );
    from.run(
        "draftbuilder.block.define",
        json!({"name": "Post", "objects": [ring], "base": [0.0, 0.0], "sources": "delete"}),
    );
    let post = created(
        &mut from,
        "draftbuilder.block.insert",
        json!({"name": "Post", "points": [[10.0, 0.0]]}),
    );
    from.run(
        "draftbuilder.clipboard.copy_base",
        json!({"objects": [post], "base": [10.0, 0.0]}),
    );
    // What happens to the source later changes nothing on the clipboard.
    from.run("draftbuilder.modify.erase", json!({"objects": [post]}));

    let mut to = drawing("millimeter");
    let own = to.run("core.draft.layer.create", json!({"name": "WALLS"}));
    assert!(own.is_object());
    for at in [[0.0, 0.0], [50.0, 0.0]] {
        to.run(PASTE, json!({"position": at}));
    }
    assert_eq!((count(&to, BLOCK), count(&to, BLOCK_REF)), (1, 2));
    // The block content is on the layer of the drawing with the name; an unused layer stays behind.
    let snapshot = to.document.snapshot();
    let (_, ring) = snapshot.iter_type(CIRCLE).unwrap().next().unwrap();
    assert_eq!(
        ring.values[entity::LAYER],
        Some(Stored::Reference(layer(&to, "WALLS")))
    );
    assert!(
        snapshot
            .iter_type(LAYER)
            .unwrap()
            .all(|(_, o)| name_of(&snapshot, o.id).as_deref() != Some("Doors"))
    );
}

#[test]
fn lengths_are_converted_between_the_units_of_the_drawings() {
    let mut from = drawing("millimeter");
    let ring = circle(&mut from, [1000.0, 2000.0], 500.0);
    from.run(COPY, json!({"objects": [ring]}));
    let mut to = drawing("meter");
    to.run("draftbuilder.clipboard.paste_original", json!({}));
    near(&circles(&to), &[[1.0, 2.0, 0.5]]);
    to.run(
        "draftbuilder.clipboard.paste_block",
        json!({"position": [10.0, 0.0]}),
    );
    let snapshot = to.document.snapshot();
    let (_, post) = snapshot.iter_type(BLOCK_REF).unwrap().next().unwrap();
    // The block keeps its millimeters, and exploding shows what the drawing shows.
    to.run(
        "draftbuilder.modify.explode",
        json!({"objects": [post.id.to_string()]}),
    );
    near(&circles(&to), &[[1.0, 2.0, 0.5], [10.5, 0.5, 0.5]]);
}

#[test]
fn a_dimension_and_a_hatch_follow_the_pasted_entities_or_are_free() {
    let mut env = drawing("millimeter");
    let ring = circle(&mut env, [0.0, 0.0], 10.0);
    let line = created(
        &mut env,
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [30.0, 0.0]]}),
    );
    let hatch = created(
        &mut env,
        "draftbuilder.hatch.create",
        json!({"fill": {"mode": "solid"}, "area": {"mode": "objects", "objects": [ring]}}),
    );
    let paste = |env: &mut Env, objects: Value| -> ObjectId {
        env.run(COPY, json!({"objects": objects}));
        env.run(PASTE, json!({"position": [100.0, 100.0]}));
        let snapshot = env.document.snapshot();
        let mut all = snapshot.iter_type(HATCH).unwrap();
        all.find(|(_, o)| o.id.to_string() != hatch)
            .map(|(_, o)| o.id)
            .unwrap()
    };
    for (objects, associated) in [(json!([hatch, ring]), true), (json!([hatch]), false)] {
        let copy = paste(&mut env, objects);
        let snapshot = env.document.snapshot();
        let found = resolve(&snapshot, copy, &DisplayOptions::default()).unwrap();
        assert_eq!(found.associated, associated);
        let parts = found.region.parts();
        assert_eq!(parts.len(), 1);
        assert!((parts[0].outer().bounding_box().min().x - 100.0).abs() < 1e-6);
        env.document.undo().wait().unwrap();
    }

    let dimension = created(
        &mut env,
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "object", "object": line}, "line": [15.0, -20.0]}),
    );
    for (objects, free) in [(json!([line, dimension]), 0), (json!([dimension]), 2)] {
        env.run(COPY, json!({"objects": objects}));
        env.run(PASTE, json!({"position": [100.0, 100.0]}));
        let snapshot = env.document.snapshot();
        let mut all = snapshot.iter_type(DIMENSION).unwrap();
        let (_, copy) = all.find(|(_, o)| o.id.to_string() != dimension).unwrap();
        let points = points_of(&copy.values);
        assert_eq!(points.iter().filter(|p| p.object.is_none()).count(), free);
        let source: ObjectId = line.parse().unwrap();
        assert!(points.iter().all(|p| p.object != Some(source)));
        drop(all);
        env.document.undo().wait().unwrap();
    }
}

#[test]
fn refused_values_change_nothing() {
    let mut env = drawing("millimeter");
    let error = env.invoke(PASTE, json!({"position": [0.0, 0.0]}));
    assert_eq!(error.unwrap_err().code(), "db.cmd.clipboard_empty");
    let ring = circle(&mut env, [0.0, 0.0], 1.0);
    env.run(COPY, json!({"objects": [ring]}));
    let before = entity_count(&env.document.snapshot());
    // An entity of a block is not in the current space.
    env.run(
        "draftbuilder.block.define",
        json!({"name": "Post", "objects": [ring], "base": [0.0, 0.0]}),
    );
    let error = env.invoke(COPY, json!({"objects": [ring]})).unwrap_err();
    assert_eq!(error.code(), "db.cmd.value_invalid");
    // The content is that of the last copy that worked.
    env.run(PASTE, json!({"position": [5.0, 5.0]}));
    assert_eq!(entity_count(&env.document.snapshot()), before + 2);
    let snapshot = env.document.snapshot();
    assert_ne!(
        owner_of(&snapshot, ring.parse().unwrap()),
        Some(env.space())
    );
}
