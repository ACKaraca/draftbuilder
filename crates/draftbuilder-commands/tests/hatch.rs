//! The hatch commands: the areas they find, the association with the boundary, undo and redo of the
//! exact content, pattern files, the typed forms, the round trip through DXF, and what they refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::ObjectId;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::display::DisplayOptions;
use arc_draft::hatch::{HATCH, HATCH_PATTERN, field, resolve};
use arc_draft::types::entity::DRAW_ORDER;
use common::Env;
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

type Values = Vec<Option<Stored>>;

/// Every hatch, pattern and boundary entity with its stored values, by identifier.
fn state(snapshot: &Snapshot) -> BTreeMap<ObjectId, Values> {
    [
        HATCH,
        HATCH_PATTERN,
        arc_draft::types::LINE,
        arc_draft::types::CIRCLE,
    ]
    .iter()
    .flat_map(|key| snapshot.iter_type(key).unwrap())
    .map(|(_, object)| (object.id, object.values.clone()))
    .collect()
}

fn values(env: &Env, id: &str) -> Values {
    let snapshot = env.document.snapshot();
    let id: ObjectId = id.parse().unwrap();
    snapshot
        .get(snapshot.resolve(id).unwrap())
        .unwrap()
        .values
        .clone()
}

fn hatches(env: &Env) -> Vec<String> {
    let snapshot = env.document.snapshot();
    let all = snapshot.iter_type(HATCH).unwrap();
    all.map(|(_, o)| o.id.to_string()).collect()
}

/// The filled area of the hatch as it resolves now, and whether it follows its boundary.
fn area(env: &Env, id: &str) -> (f64, bool) {
    let snapshot = env.document.snapshot();
    let resolution = resolve(&snapshot, id.parse().unwrap(), &DisplayOptions::default()).unwrap();
    let parts = resolution.region.parts().iter();
    let area = parts
        .map(|part| {
            let holes: f64 = part.holes().iter().map(|h| h.signed_area().abs()).sum();
            part.outer().signed_area().abs() - holes
        })
        .sum();
    (area, resolution.associated)
}

fn is_area(env: &Env, id: &str, expected: f64, associated: bool) {
    let (area, follows) = area(env, id);
    assert!((area - expected).abs() < 1e-6, "{area} {expected}");
    assert_eq!(follows, associated);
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

fn draw(env: &mut Env, command: &str, params: Value) -> String {
    let created = env.run(&format!("draftbuilder.draw.{command}"), params);
    created["ids"][0].as_str().unwrap().to_owned()
}

fn circle(env: &mut Env, center: [f64; 2], radius: f64) -> String {
    let shape = json!({"mode": "center", "center": center, "radius": radius});
    draw(env, "circle", json!({"shape": shape}))
}

fn rectangle(env: &mut Env, a: [f64; 2], b: [f64; 2]) -> Vec<String> {
    let corners = [a, [b[0], a[1]], b, [a[0], b[1]], a];
    let created = env.run("draftbuilder.draw.line", json!({"points": corners}));
    let ids = created["ids"].as_array().unwrap().iter();
    ids.map(|id| id.as_str().unwrap().to_owned()).collect()
}

fn hatch(env: &mut Env, area: Value, more: Value) -> String {
    let mut params = json!({"area": area, "fill": {"mode": "solid"}});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    let created = run_and_replay(env, "draftbuilder.hatch.create", params);
    created["ids"][0].as_str().unwrap().to_owned()
}

fn at(x: f64, y: f64) -> Value {
    json!({"mode": "points", "points": [[x, y]]})
}

fn boundary(env: &Env, id: &str) -> usize {
    match &values(env, id)[field::OBJECTS] {
        Some(Stored::List(items)) => items.len(),
        _ => 0,
    }
}

fn order(env: &Env, id: &str) -> i64 {
    match values(env, id)[DRAW_ORDER] {
        Some(Stored::I64(order)) => order,
        _ => 0,
    }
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

const PI: f64 = std::f64::consts::PI;

#[test]
fn a_pick_finds_the_area_and_its_islands_and_refers_only_to_its_boundary() {
    let mut env = drawing();
    let sides = rectangle(&mut env, [0.0, 0.0], [100.0, 50.0]);
    let hole = circle(&mut env, [50.0, 25.0], 10.0);
    circle(&mut env, [50.0, 25.0], 5.0);
    circle(&mut env, [500.0, 25.0], 10.0);
    // A line through the area cuts it: the pick fills one side only.
    let full = 5000.0;
    let id = hatch(&mut env, at(5.0, 5.0), json!({}));
    is_area(&env, &id, full - 100.0 * PI + 25.0 * PI, true);
    assert_eq!(boundary(&env, &id), 6);
    assert!(order(&env, &id) < order(&env, &sides[0]));

    let id = hatch(
        &mut env,
        at(5.0, 5.0),
        json!({"island": "outermost", "place": "front"}),
    );
    is_area(&env, &id, full - 100.0 * PI, true);
    assert_eq!(boundary(&env, &id), 5);
    assert!(order(&env, &id) > order(&env, &hole));

    let id = hatch(&mut env, at(5.0, 5.0), json!({"island": "ignore"}));
    is_area(&env, &id, full, true);
    assert_eq!(boundary(&env, &id), 4);

    let id = hatch(
        &mut env,
        json!({"mode": "objects", "objects": sides}),
        json!({"associative": false}),
    );
    is_area(&env, &id, full, false);

    env.run(
        "draftbuilder.draw.line",
        json!({"points": [[20.0, -10.0], [20.0, 60.0]]}),
    );
    let id = hatch(&mut env, at(5.0, 5.0), json!({}));
    is_area(&env, &id, 1000.0, true);
    assert!(values(&env, &id)[field::PICK].is_some());
}

#[test]
fn a_hatch_follows_its_boundary_and_keeps_its_shape_without_it() {
    let mut env = drawing();
    let ring = circle(&mut env, [0.0, 0.0], 10.0);
    let id = hatch(&mut env, at(1.0, 1.0), json!({}));
    let full = 100.0 * PI;
    // The boundary moves far away from the picked point.
    let far = json!({"objects": [ring], "displacement": [500.0, 0.0]});
    run_and_replay(&mut env, "draftbuilder.modify.move", far);
    is_area(&env, &id, full, true);

    // Copied with its boundary, the copy follows the copied circle.
    let both = json!({"objects": [ring, id], "base": [0.0, 0.0], "targets": [[0.0, 100.0]]});
    run_and_replay(&mut env, "draftbuilder.modify.copy", both);
    let copy = hatches(&env).into_iter().find(|h| *h != id).unwrap();
    is_area(&env, &copy, full, true);
    assert_ne!(
        values(&env, &copy)[field::OBJECTS],
        values(&env, &id)[field::OBJECTS]
    );

    // Moved alone, the hatch is freed and keeps the shape it had.
    let alone = json!({"objects": [id], "displacement": [0.0, 50.0]});
    run_and_replay(&mut env, "draftbuilder.modify.move", alone);
    is_area(&env, &id, full, false);

    let detach = json!({"objects": [copy], "detach": true});
    run_and_replay(&mut env, "draftbuilder.hatch.edit", detach);
    is_area(&env, &copy, full, false);
}

#[test]
fn stretch_takes_hatches_along() {
    let mut env = drawing();
    let sides = rectangle(&mut env, [0.0, 0.0], [100.0, 50.0]);
    let follows = hatch(&mut env, at(5.0, 5.0), json!({}));
    let free = hatch(
        &mut env,
        json!({"mode": "objects", "objects": sides}),
        json!({"associative": false}),
    );
    let window =
        json!({"first": [90.0, -10.0], "second": [110.0, 60.0], "displacement": [20.0, 0.0]});
    run_and_replay(&mut env, "draftbuilder.modify.stretch", window);
    is_area(&env, &follows, 6000.0, true);
    is_area(&env, &free, 6000.0, false);
}

#[test]
fn edit_changes_what_it_is_told_and_keeps_the_rest() {
    let mut env = drawing();
    circle(&mut env, [0.0, 0.0], 10.0);
    let id = hatch(
        &mut env,
        at(1.0, 1.0),
        json!({"fill": {"mode": "named", "name": "Diagonal-Lines"}, "scale": 2.0, "angle": 0.5}),
    );
    let old = values(&env, &id);
    assert!(old[field::PATTERN].is_some());
    let edit = json!({"objects": [id], "scale": 3.0, "origin": [1.0, 2.0]});
    run_and_replay(&mut env, "draftbuilder.hatch.edit", edit);
    let new = values(&env, &id);
    assert_eq!(new[field::SCALE], Some(Stored::F64(3.0)));
    for kept in [field::PATTERN, field::ANGLE, field::OBJECTS, field::KIND] {
        assert_eq!(new[kept], old[kept]);
    }
    let lines =
        json!({"objects": [id], "fill": {"mode": "lines", "spacing": 2.5, "crossed": true}});
    run_and_replay(&mut env, "draftbuilder.hatch.edit", lines);
    let new = values(&env, &id);
    assert_eq!(new[field::PATTERN], None);
    assert!(matches!(&new[field::INLINE], Some(Stored::List(l)) if l.len() == 2));
}

const PAT: &str = "\u{feff}; a comment\n*Tiles, Square tiles\n0, 0,0, 0,10\n90, 0,0, 0,10 ; second\n\n*DASHED\n45, 0,0, 1,2, 3,-1,0,-1,\n*Diagonal-Lines, mine\n0,0,0,0,1\n";

#[test]
fn a_pattern_file_loads_and_a_bad_line_is_named() {
    let mut env = drawing();
    env.write("a.pat", PAT.as_bytes());
    let path = env.path("a.pat");
    let load = "draftbuilder.hatch.load_patterns";
    let result = run_and_replay(&mut env, load, json!({"path": path}));
    assert_eq!(
        result["added"],
        json!(["Tiles", "DASHED", "Diagonal-Lines"])
    );
    let again = env.run(load, json!({"path": path}));
    assert_eq!(again["kept"].as_array().unwrap().len(), 3);
    circle(&mut env, [0.0, 0.0], 100.0);
    let tiles = json!({"fill": {"mode": "named", "name": "TILES"}});
    hatch(&mut env, at(1.0, 1.0), tiles);

    for (text, line) in [
        ("*A\n0,0,0,0,1\n0,0,0,x,1\n", Some("Text(\"3\")")),
        ("*A\n0,0,0,0\n", Some("Text(\"2\")")),
        ("0,0,0,0,1\n", Some("Text(\"1\")")),
        ("*A\n0,0,0,0,0\n", Some("Text(\"2\")")),
        ("*A\n0,0,0,0,nan\n", Some("Text(\"2\")")),
        ("*A\n*B\n0,0,0,0,1\n", None),
        ("", None),
    ] {
        let before = state(&env.document.snapshot());
        let path = env.write("bad.pat", text.as_bytes());
        let error = env.invoke(load, json!({"path": path})).unwrap_err();
        assert_eq!(error.code(), "db.cmd.pattern_file_invalid", "{text}");
        let found = error.details().iter().find(|(k, _)| **k == "line");
        assert_eq!(
            found.map(|(_, v)| format!("{v:?}")).as_deref(),
            line,
            "{text}"
        );
        assert_eq!(state(&env.document.snapshot()), before);
    }
}

#[test]
fn hatches_survive_a_save_to_dxf_and_an_open() {
    let mut env = drawing();
    let ring = circle(&mut env, [0.0, 0.0], 10.0);
    let named = json!({"fill": {"mode": "named", "name": "brick-bond"}, "scale": 2.0});
    hatch(&mut env, at(1.0, 1.0), named);
    rectangle(&mut env, [100.0, 0.0], [200.0, 50.0]);
    hatch(&mut env, at(101.0, 1.0), json!({}));
    // The boundary changes after the hatch was made.
    let twice = json!({"objects": [ring], "base": [0.0, 0.0], "factor": 2.0});
    env.run("draftbuilder.modify.scale", twice);
    let areas = |env: &Env| {
        let mut all: Vec<f64> = hatches(env).iter().map(|h| area(env, h).0).collect();
        all.sort_by(f64::total_cmp);
        all
    };
    let before = areas(&env);
    assert!((before[0] - 400.0 * PI).abs() < 1e-6);
    let path = env.path("hatch.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("hatch.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    for (a, b) in areas(&read).iter().zip(&before) {
        assert!((a - b).abs() < 1e-6, "{a} {b}");
    }
    assert_eq!(hatches(&read).len(), 2);
}

#[test]
fn the_typed_forms_make_hatches_and_remember_the_pattern() {
    let mut env = drawing();
    circle(&mut env, [0.0, 0.0], 10.0);
    circle(&mut env, [100.0, 0.0], 10.0);
    type_lines(
        &env,
        &[
            "HATCH",
            "pattern",
            "square-grid",
            "scale",
            "2",
            "angle",
            "30",
            "0,0",
            "100,0",
            "",
        ],
    );
    assert_eq!(hatches(&env).len(), 2);
    let first = hatches(&env)[0].clone();
    let stored = values(&env, &first);
    assert_eq!(stored[field::SCALE], Some(Stored::F64(2.0)));
    assert!(matches!(stored[field::ANGLE], Some(Stored::F64(a)) if (a - PI / 6.0).abs() < 1e-12));
    // Enter takes the pattern, the scale and the angle used last.
    type_lines(&env, &["H", "0,0", ""]);
    let all = hatches(&env);
    let new = all
        .iter()
        .find(|h| values(&env, h)[field::OBJECTS] == stored[field::OBJECTS] && **h != first);
    let new = values(&env, new.unwrap());
    for same in [field::PATTERN, field::SCALE, field::ANGLE] {
        assert_eq!(new[same], stored[same]);
    }
    type_lines(&env, &["HATCH", "lines", "3", "yes", "100,0", ""]);
    type_lines(&env, &["HATCH", "pattern", "solid", "0,0", ""]);
    assert_eq!(hatches(&env).len(), 5);
    let path = env.write("a.pat", PAT.as_bytes());
    type_lines(&env, &["HATCHLOAD", &path]);
}

#[test]
fn refused_values_change_nothing() {
    let mut env = drawing();
    let open = env.run(
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [5.0, 0.0]]}),
    );
    let open = open["ids"][0].clone();
    let ring = circle(&mut env, [50.0, 0.0], 10.0);
    let before = state(&env.document.snapshot());
    let solid = json!({"mode": "solid"});
    let inside = at(50.0, 0.0);
    for (command, params, code) in [
        (
            "create",
            json!({"area": at(500.0, 0.0), "fill": solid}),
            None,
        ),
        (
            "create",
            json!({"area": {"mode": "objects", "objects": [open]}, "fill": solid}),
            Some("draft.hatch.boundary_invalid"),
        ),
        (
            "create",
            json!({"area": inside, "fill": {"mode": "named", "name": "no such"}}),
            Some("draft.pattern.unknown"),
        ),
        (
            "create",
            json!({"area": inside, "fill": solid, "scale": 0.0}),
            None,
        ),
        (
            "create",
            json!({"area": inside, "fill": {"mode": "lines", "spacing": 0.0}}),
            None,
        ),
        ("edit", json!({"objects": [ring], "scale": 2.0}), None),
    ] {
        let name = format!("draftbuilder.hatch.{command}");
        let error = env.invoke(&name, params.clone()).unwrap_err();
        if let Some(code) = code {
            assert_eq!(error.code(), code, "{command} {params}");
        }
        assert_eq!(
            state(&env.document.snapshot()),
            before,
            "{command} {params}"
        );
    }
}
