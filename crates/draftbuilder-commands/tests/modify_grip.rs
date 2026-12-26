//! GRIP: which points an entity shows as grips, what moving each one makes, its refusals, and undo and
//! redo of the exact content; and grips in the window: a click on one starts the move.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_base::{Limits, ObjectId};
use arc_doc::Value;
use arc_draft::types::ENTITIES;
use arc_draft_dxf::fields::Reader;
use arc_geom::Curve2;
use arc_geom::encoding::GeomCodec;
use common::Env;
use draftbuilder_commands::interaction::{Controller, CrossingPicker, Event, Outputs};
use draftbuilder_commands::modify::grip::grips;
use serde_json::{Value as Json, json};

/// The stored values of every entity, by identifier.
fn content(env: &Env) -> Vec<String> {
    let snapshot = env.document.snapshot();
    let mut out = Vec::new();
    for key in ENTITIES {
        for (_, object) in snapshot.iter_type(key).unwrap() {
            out.push(format!("{:?} {key} {:?}", object.id, object.values));
        }
    }
    out.sort();
    out
}

fn value(env: &Env, id: &str, field: &str) -> Value {
    let id: ObjectId = id.parse().unwrap();
    let snapshot = env.document.snapshot();
    let handle = snapshot.resolve(id).unwrap();
    let key = snapshot.type_key(handle).unwrap().as_str().to_owned();
    let object = snapshot.get(handle).unwrap();
    let reader = Reader::new(snapshot.registry(), &key, &object.values);
    reader.get(field).unwrap().clone()
}

fn curve(env: &Env, id: &str) -> Curve2 {
    let Value::Geometry(bytes) = value(env, id, "geometry") else {
        panic!("no geometry")
    };
    Curve2::decode(&bytes.0, &Limits::DEFAULT).unwrap()
}

fn setup() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env
}

fn draw(env: &mut Env, command: &str, params: Json) -> String {
    let made = env.run(command, params);
    made["ids"][0].as_str().unwrap().to_owned()
}

/// Moves the grip at `grip` of `id` to `to`, and checks that undo and redo give the exact content.
fn move_grip(env: &mut Env, ids: &[&str], grip: [f64; 2], to: [f64; 2]) {
    let before = content(env);
    env.run(
        "draftbuilder.modify.grip",
        json!({"objects": ids, "grip": grip, "to": to}),
    );
    let after = content(env);
    assert_ne!(before, after);
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(content(env), before);
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(content(env), after);
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_ends_of_lines_and_the_vertices_of_polylines_that_meet_move_together() {
    let mut env = setup();
    let line = draw(
        &mut env,
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [10.0, 0.0]]}),
    );
    let path = draw(
        &mut env,
        "draftbuilder.draw.polyline",
        json!({"vertices": [{"point": [10.0, 0.0]}, {"point": [10.0, 5.0]}, {"point": [0.0, 5.0]}]}),
    );
    move_grip(&mut env, &[&line, &path], [10.0, 0.0], [20.0, 1.0]);
    let Curve2::Segment(s) = curve(&env, &line) else {
        panic!("a line")
    };
    assert_eq!([s.start().x, s.end().x, s.end().y], [0.0, 20.0, 1.0]);
    let Curve2::Polyline(p) = curve(&env, &path) else {
        panic!("a polyline")
    };
    let xs: Vec<f64> = p.vertices().iter().map(|v| v.point.x).collect();
    assert_eq!(xs, [20.0, 10.0, 0.0]);

    // The middle of a line moves it.
    move_grip(&mut env, &[&line], [10.0, 0.5], [10.0, 10.5]);
    let Curve2::Segment(s) = curve(&env, &line) else {
        panic!("a line")
    };
    assert_eq!([s.start().y, s.end().y], [10.0, 11.0]);
}

#[test]
fn a_circle_takes_its_radius_and_an_arc_goes_through_the_moved_point() {
    let mut env = setup();
    let circle = draw(
        &mut env,
        "draftbuilder.draw.circle",
        json!({"shape": {"mode": "center", "center": [0.0, 0.0], "radius": 5.0}}),
    );
    move_grip(&mut env, &[&circle], [5.0, 0.0], [8.0, 0.0]);
    move_grip(&mut env, &[&circle], [0.0, 0.0], [1.0, 2.0]);
    let Curve2::Circle(c) = curve(&env, &circle) else {
        panic!("a circle")
    };
    assert_eq!([c.center().x, c.center().y, c.radius()], [1.0, 2.0, 8.0]);

    let arc = draw(
        &mut env,
        "draftbuilder.draw.arc",
        json!({"shape": {"method": "three_points", "start": [10.0, 0.0], "second": [0.0, 10.0], "end": [-10.0, 0.0]}}),
    );
    move_grip(&mut env, &[&arc], [0.0, 10.0], [0.0, 5.0]);
    let Curve2::Arc(a) = curve(&env, &arc) else {
        panic!("an arc")
    };
    assert!(near(a.radius(), 12.5) && near(a.center().y, -7.5), "{a:?}");
}

#[test]
fn a_text_moves_a_dimension_line_moves_alone_and_an_entity_without_the_grip_is_refused() {
    let mut env = setup();
    let text = draw(
        &mut env,
        "draftbuilder.text.line",
        json!({"position": [1.0, 1.0], "lines": ["Room"], "height": 2.0}),
    );
    move_grip(&mut env, &[&text], [1.0, 1.0], [4.0, 5.0]);
    assert_eq!(
        value(&env, &text, "position"),
        Value::Point2(arc_base::math::Point2::new(4.0, 5.0))
    );
    let other = env.invoke(
        "draftbuilder.modify.grip",
        json!({"objects": [text], "grip": [9.0, 9.0], "to": [0.0, 0.0]}),
    );
    assert_eq!(other.unwrap_err().code(), "db.cmd.value_invalid");

    let made = env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [10.0, 0.0]}, "line": [5.0, 4.0]}),
    );
    let dimension = made["ids"][0].as_str().or(made["id"].as_str()).unwrap();
    let Value::Point2(at) = value(&env, dimension, "line_position") else {
        panic!("a dimension line")
    };
    move_grip(&mut env, &[dimension], [at.x, at.y], [5.0, 9.0]);
    assert_eq!(
        value(&env, dimension, "line_position"),
        Value::Point2(arc_base::math::Point2::new(5.0, 9.0))
    );
}

#[test]
fn a_locked_layer_shows_no_grips() {
    let mut env = setup();
    let line = draw(
        &mut env,
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [10.0, 0.0]]}),
    );
    let id: ObjectId = line.parse().unwrap();
    let snapshot = env.document.snapshot();
    assert_eq!(
        grips(&snapshot, &[id]),
        [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]]
    );
    env.run("draftbuilder.layer.lock", json!({"objects": [line]}));
    assert!(grips(&env.document.snapshot(), &[id]).is_empty());
}

#[test]
fn a_click_on_a_grip_moves_it_with_the_next_point_and_the_selection_stays() {
    let mut env = setup();
    let line = draw(
        &mut env,
        "draftbuilder.draw.line",
        json!({"points": [[0.0, 0.0], [10.0, 0.0]]}),
    );
    let mut controller = Controller::new().unwrap();
    let send = |controller: &mut Controller, event| -> Outputs {
        let out = controller.handle(&env.document, event, &CrossingPicker);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        out
    };
    // The controller works in meters; the drawing is in millimeters.
    let at = |x: f64, y: f64| [x / 1000.0, y / 1000.0];
    let aperture = 0.0005;
    let click = |x, y| Event::Click {
        at: at(x, y),
        aperture,
    };
    let out = send(&mut controller, click(3.0, 0.0));
    assert_eq!(out.grips.len(), 3);
    let out = send(&mut controller, click(10.1, 0.1));
    assert_eq!(out.hot, Some(at(10.0, 0.0)));
    let moved = Event::Move {
        at: at(30.0, 40.0),
        aperture,
    };
    let out = send(&mut controller, moved);
    assert_eq!(out.result, [vec![at(0.0, 0.0), at(30.0, 40.0)]]);
    // A cancel leaves the line, the selection and its grips.
    let out = send(&mut controller, Event::Escape);
    assert_eq!(
        (out.hot, out.grips.len(), out.selection.len()),
        (None, 3, 1)
    );

    send(&mut controller, click(10.0, 0.0));
    let out = send(&mut controller, Event::Submit("30,40".into()));
    assert_eq!(out.selection, [line.parse().unwrap()]);
    let Curve2::Segment(s) = curve(&env, &line) else {
        panic!("a line")
    };
    assert_eq!([s.end().x, s.end().y], [30.0, 40.0]);
}
