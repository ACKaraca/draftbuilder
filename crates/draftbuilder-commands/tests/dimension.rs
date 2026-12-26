//! The dimension commands: what they measure, the association with the geometry, undo and redo of
//! the exact content, the typed forms, the round trip through DXF, and what they refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

use arc_base::ObjectId;
use arc_base::math::Point2;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::dimension::{
    DIMENSION, Definition, Kind, field, measure, points_of, resolve_definition_point,
};
use arc_draft::style::DIM_STYLE;
use arc_draft::types::entity::DRAW_ORDER;
use arc_draft::types::{f64_at, text_at};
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

/// Every dimension and dimension style with its stored values, by identifier.
fn state(snapshot: &Snapshot) -> BTreeMap<ObjectId, Values> {
    [DIMENSION, DIM_STYLE]
        .iter()
        .flat_map(|key| snapshot.iter_type(key).unwrap())
        .map(|(_, object)| (object.id, object.values.clone()))
        .collect()
}

/// The stored values of the dimensions, in creation order.
fn dimensions(env: &Env) -> Vec<Values> {
    let snapshot = env.document.snapshot();
    let mut all: Vec<Values> = snapshot
        .iter_type(DIMENSION)
        .unwrap()
        .map(|(_, o)| o.values.clone())
        .collect();
    all.sort_by_key(|v| match v[DRAW_ORDER] {
        Some(Stored::I64(order)) => order,
        _ => 0,
    });
    all
}

fn line_of(values: &Values) -> Point2 {
    match values[field::LINE_POSITION] {
        Some(Stored::Point2(p)) => p,
        _ => panic!("no line position"),
    }
}

/// What the dimension measures now, from the points as they resolve now.
fn measured(env: &Env, values: &Values) -> f64 {
    let snapshot = env.document.snapshot();
    let Some(Stored::Enum(kind)) = values[field::KIND] else {
        panic!("no kind");
    };
    let definition = Definition {
        kind: Kind::of(kind).unwrap(),
        points: points_of(values)
            .iter()
            .map(|p| {
                resolve_definition_point(&snapshot, p)
                    .unwrap()
                    .unwrap_or(p.position)
            })
            .collect(),
        line_position: line_of(values),
        text_position: None,
        rotation: f64_at(values, field::ROTATION).unwrap(),
    };
    measure(&definition, &draftbuilder_commands::tolerance::drafting()).unwrap()
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} {b}");
}

fn all_measured(env: &Env) -> Vec<f64> {
    dimensions(env)
        .iter()
        .map(|v| (measured(env, v) * 1e6).round() / 1e6)
        .collect()
}

/// Draws the entity and gives its identifier.
fn draw(env: &mut Env, command: &str, params: Value) -> String {
    let created = env.run(&format!("draftbuilder.draw.{command}"), params);
    created["ids"][0].as_str().unwrap().to_owned()
}

fn line(env: &mut Env, a: [f64; 2], b: [f64; 2]) -> String {
    draw(env, "line", json!({"points": [a, b]}))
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

/// Types the lines at the command line; the last one must run the command.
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

#[test]
fn each_command_measures_and_undoes_and_redoes_its_exact_content() {
    let mut env = drawing();
    let first = line(&mut env, [0.0, 0.0], [30.0, 40.0]);
    let second = line(&mut env, [0.0, 0.0], [50.0, 0.0]);
    let circle = draw(
        &mut env,
        "circle",
        json!({"shape": {"mode": "center", "center": [100.0, 0.0], "radius": 7.0}}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.style",
        json!({"name": "Plan", "text_height": 3.0, "precision": 1}),
    );
    let points = json!({"mode": "points", "first": [0.0, 0.0], "second": [30.0, 40.0]});
    for (command, params) in [
        (
            "linear",
            json!({"measured": points, "line": [15.0, 60.0], "style": "PLAN", "text": "<> mm"}),
        ),
        ("linear", json!({"measured": points, "line": [90.0, 20.0]})),
        (
            "linear",
            json!({"measured": points, "line": [90.0, 20.0], "rotation": 0.0}),
        ),
        (
            "aligned",
            json!({"measured": {"mode": "object", "object": first}, "line": [0.0, 30.0]}),
        ),
        (
            "angular",
            json!({"angle": {"mode": "lines", "first": first, "second": second},
                   "line": [20.0, 10.0]}),
        ),
        (
            "angular",
            json!({"angle": {"mode": "points", "vertex": [0.0, 0.0], "first": [5.0, 0.0],
                             "second": [0.0, 5.0]}, "line": [4.0, 4.0]}),
        ),
        ("radius", json!({"object": circle, "line": [110.0, 0.0]})),
        ("diameter", json!({"object": circle, "line": [100.0, 20.0]})),
        // A leader that runs up measures x, one that runs sideways y.
        (
            "ordinate",
            json!({"feature": [30.0, 40.0], "line": [32.0, 60.0]}),
        ),
        (
            "ordinate",
            json!({"feature": [30.0, 40.0], "line": [60.0, 42.0], "origin": [0.0, 10.0]}),
        ),
        // The origin itself has an ordinate, zero.
        (
            "ordinate",
            json!({"feature": [0.0, 0.0], "line": [0.0, 20.0], "ordinate": "x"}),
        ),
    ] {
        run_and_replay(
            &mut env,
            &format!("draftbuilder.dimension.{command}"),
            params,
        );
    }
    let angle = 40_f64.atan2(30.0);
    let expected = [
        30.0, 40.0, 30.0, 50.0, angle, FRAC_PI_2, 7.0, 14.0, 30.0, 30.0, 0.0,
    ];
    let all = dimensions(&env);
    assert_eq!(all.len(), expected.len());
    for (values, expected) in all.iter().zip(expected) {
        close(measured(&env, values), expected);
    }
    assert_eq!(text_at(&all[0], field::TEXT_OVERRIDE), Some("{} mm"));
    assert!(matches!(all[0][field::STYLE], Some(Stored::Reference(_))));
}

#[test]
fn an_arc_gives_its_own_angle() {
    let mut env = drawing();
    let arc = draw(
        &mut env,
        "arc",
        json!({"shape": {"method": "start_center_angle", "start": [10.0, 0.0], "center": [0.0, 0.0],
                         "angle": 1.5 * PI}}),
    );
    env.run(
        "draftbuilder.dimension.angular",
        json!({"angle": {"mode": "arc", "object": arc}, "line": [-15.0, 0.0]}),
    );
    close(measured(&env, &dimensions(&env)[0]), 1.5 * PI);
}

#[test]
fn dimensions_follow_the_geometry_they_were_made_on() {
    let mut env = drawing();
    let a = line(&mut env, [0.0, 0.0], [30.0, 0.0]);
    // One point on the end of the line, the other free.
    env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]},
               "line": [15.0, -10.0]}),
    );
    env.run(
        "draftbuilder.dimension.aligned",
        json!({"measured": {"mode": "points", "first": [30.0, 0.0], "second": [30.0, 100.0]},
               "line": [60.0, 50.0]}),
    );
    env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "object", "object": a}, "line": [15.0, -20.0]}),
    );
    env.run(
        "draftbuilder.modify.stretch",
        json!({"first": [25.0, -1.0], "second": [35.0, 1.0], "displacement": [10.0, 0.0]}),
    );
    assert_eq!(
        all_measured(&env),
        [40.0, (100.0_f64.hypot(10.0) * 1e6).round() / 1e6, 40.0]
    );
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(all_measured(&env), [30.0, 100.0, 30.0]);
}

#[test]
fn a_dimension_moved_or_copied_alone_keeps_its_length_and_lets_go() {
    let mut env = drawing();
    let a = line(&mut env, [0.0, 0.0], [30.0, 0.0]);
    let made = env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "object", "object": a}, "line": [15.0, -20.0]}),
    );
    let dimension = &made["ids"][0];
    // Its geometry changes first, so the stored points are old.
    env.run(
        "draftbuilder.modify.stretch",
        json!({"first": [25.0, -1.0], "second": [35.0, 1.0], "displacement": [10.0, 0.0]}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.modify.copy",
        json!({"objects": [dimension], "base": [0.0, 0.0], "targets": [[0.0, 50.0]]}),
    );
    // The line and its dimension move together and stay together.
    run_and_replay(
        &mut env,
        "draftbuilder.modify.move",
        json!({"objects": [a, dimension], "displacement": [0.0, 5.0]}),
    );
    let associated = |env: &Env| -> Vec<bool> {
        dimensions(env)
            .iter()
            .map(|v| points_of(v).iter().all(|p| p.object.is_some()))
            .collect()
    };
    assert_eq!(associated(&env), [true, false]);
    run_and_replay(
        &mut env,
        "draftbuilder.modify.move",
        json!({"objects": [dimension], "displacement": [0.0, 5.0]}),
    );
    assert_eq!(associated(&env), [false, false]);
    assert_eq!(all_measured(&env), [40.0, 40.0]);
    close(line_of(&dimensions(&env)[0]).y, -10.0);
    // Copied with its geometry, the copy follows the copied line.
    let made = env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "object", "object": a}, "line": [15.0, -20.0]}),
    );
    env.run(
        "draftbuilder.modify.copy",
        json!({"objects": [a, made["ids"][0]], "base": [0.0, 0.0], "targets": [[0.0, 90.0]]}),
    );
    assert_eq!(associated(&env), [false, false, true, true]);
}

#[test]
fn a_stretch_moves_the_free_points_and_the_line_inside_the_window() {
    let mut env = drawing();
    env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]},
               "line": [15.0, 20.0]}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.modify.stretch",
        json!({"first": [25.0, -1.0], "second": [35.0, 1.0], "displacement": [10.0, 0.0]}),
    );
    assert_eq!(all_measured(&env), [40.0]);
    close(line_of(&dimensions(&env)[0]).y, 20.0);
    run_and_replay(
        &mut env,
        "draftbuilder.modify.stretch",
        json!({"first": [-5.0, 15.0], "second": [45.0, 25.0], "displacement": [0.0, 7.0]}),
    );
    assert_eq!(all_measured(&env), [40.0]);
    close(line_of(&dimensions(&env)[0]).y, 27.0);
}

#[test]
fn baseline_and_continued_dimensions_go_on_from_a_dimension() {
    let mut env = drawing();
    let base = env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [10.0, 0.0]},
               "line": [5.0, 20.0]}),
    );
    let base = &base["ids"][0];
    let points = json!([[25.0, 0.0], [45.0, 3.0]]);
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.continue",
        json!({"base": base, "points": points}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.baseline",
        json!({"base": base, "points": points}),
    );
    assert_eq!(all_measured(&env), [10.0, 15.0, 20.0, 25.0, 45.0]);
    // Continued ones share the line; baseline ones step away by four text heights of 2.5.
    let heights: Vec<f64> = dimensions(&env).iter().map(|v| line_of(v).y).collect();
    assert_eq!(heights, [20.0, 20.0, 20.0, 30.0, 40.0]);
}

#[test]
fn the_chain_of_an_aligned_dimension_keeps_its_direction() {
    let mut env = drawing();
    let base = env.run(
        "draftbuilder.dimension.aligned",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [3.0, 4.0]},
               "line": [-4.0, 3.0]}),
    );
    env.run(
        "draftbuilder.dimension.baseline",
        json!({"base": base["ids"][0], "points": [[6.0, 8.0]], "spacing": 5.0}),
    );
    let all = dimensions(&env);
    close(measured(&env, &all[1]), 10.0);
    let line = line_of(&all[1]);
    close(line.x, -8.0);
    close(line.y, 6.0);
}

#[test]
fn typed_dimensions_take_their_options_and_the_last_style() {
    let mut env = drawing();
    let id = line(&mut env, [0.0, 0.0], [30.0, 40.0]);
    type_lines(&env, &["DIMSTYLE", "Plan", "2", "3", "1.5", "0"]);
    type_lines(
        &env,
        &["DIMLINEAR", "0,0", "30,40", "v", "t", "H = <>", "15,60"],
    );
    type_lines(&env, &["DLI", "", &id, "r", "90", "h", "15,60"]);
    type_lines(&env, &["DAL", "0,0", "30,40", "0,30"]);
    type_lines(&env, &["DIMCONTINUE", "", "60,80", ""]);
    type_lines(&env, &["DIMANGULAR", "", "0,0", "10,0", "0,10", "5,5"]);
    assert_eq!(
        all_measured(&env),
        [40.0, 30.0, 50.0, 50.0, (FRAC_PI_2 * 1e6).round() / 1e6]
    );
    let all = dimensions(&env);
    assert_eq!(text_at(&all[0], field::TEXT_OVERRIDE), Some("H = {}"));
    for values in &all {
        assert!(matches!(values[field::STYLE], Some(Stored::Reference(_))));
    }
    let snapshot = env.document.snapshot();
    let (_, style) = snapshot.iter_type(DIM_STYLE).unwrap().next().unwrap();
    let reader = arc_draft_dxf::fields::Reader::new(snapshot.registry(), DIM_STYLE, &style.values);
    close(reader.f64_or("overall_scale", 0.0), 2.0);
    close(reader.f64_or("text_height", 0.0), 3.0);
    close(reader.f64_or("arrow_size", 0.0), 1.5);
    assert_eq!(reader.get("precision"), Some(&Stored::I64(0)));
}

#[test]
fn dimensions_survive_a_save_to_dxf_and_an_open() {
    let mut env = drawing();
    line(&mut env, [0.0, 0.0], [30.0, 0.0]);
    let circle = draw(
        &mut env,
        "circle",
        json!({"shape": {"mode": "center", "center": [100.0, 0.0], "radius": 7.0}}),
    );
    env.run(
        "draftbuilder.dimension.style",
        json!({"name": "Plan", "overall_scale": 2.0, "text_height": 3.0, "text_gap": 0.5,
               "arrow_size": 1.5, "extension_offset": 0.4, "extension_beyond": 0.8,
               "measurement_scale": 10.0, "precision": 1}),
    );
    env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]},
               "line": [15.0, -10.0], "style": "Plan", "text": "<> mm"}),
    );
    env.run(
        "draftbuilder.dimension.angular",
        json!({"angle": {"mode": "points", "vertex": [0.0, 0.0], "first": [5.0, 0.0],
                         "second": [0.0, 5.0]}, "line": [4.0, 4.0]}),
    );
    env.run(
        "draftbuilder.dimension.diameter",
        json!({"object": circle, "line": [120.0, 0.0]}),
    );
    env.run(
        "draftbuilder.modify.stretch",
        json!({"first": [25.0, -1.0], "second": [35.0, 1.0], "displacement": [10.0, 0.0]}),
    );
    let before = all_measured(&env);
    assert_eq!(before[0], 40.0);
    let path = env.path("dimension.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("dimension.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(all_measured(&read), before);
    let all = dimensions(&read);
    assert_eq!(text_at(&all[0], field::TEXT_OVERRIDE), Some("{} mm"));
    let Some(Stored::Reference(style)) = all[0][field::STYLE] else {
        panic!("no style");
    };
    let snapshot = read.document.snapshot();
    assert_eq!(common::name_of(&snapshot, style).as_deref(), Some("Plan"));
    let object = snapshot.get(snapshot.resolve(style).unwrap()).unwrap();
    let reader = arc_draft_dxf::fields::Reader::new(snapshot.registry(), DIM_STYLE, &object.values);
    for (name, expected) in [
        ("overall_scale", 2.0),
        ("text_height", 3.0),
        ("text_gap", 0.5),
        ("arrow_size", 1.5),
        ("extension_offset", 0.4),
        ("extension_beyond", 0.8),
        ("measurement_scale", 10.0),
    ] {
        close(reader.f64_or(name, 0.0), expected);
    }
    assert_eq!(reader.get("precision"), Some(&Stored::I64(1)));
}

#[test]
fn refused_values_change_nothing() {
    let mut env = drawing();
    let line = line(&mut env, [0.0, 0.0], [30.0, 0.0]);
    let radius = draw(
        &mut env,
        "circle",
        json!({"shape": {"mode": "center", "center": [100.0, 0.0], "radius": 7.0}}),
    );
    let on_circle = env.run(
        "draftbuilder.dimension.radius",
        json!({"object": radius, "line": [110.0, 0.0]}),
    );
    let before = state(&env.document.snapshot());
    let points = json!({"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]});
    for (command, params, code) in [
        (
            "linear",
            json!({"measured": points, "line": [0.0, 9.0], "style": "none"}),
            "db.cmd.dimension_style_unknown",
        ),
        // The points are not apart along the vertical.
        (
            "linear",
            json!({"measured": points, "line": [0.0, 9.0], "rotation": FRAC_PI_2}),
            "draft.dimension.degenerate",
        ),
        (
            "aligned",
            json!({"measured": {"mode": "object", "object": radius}, "line": [0.0, 9.0]}),
            "db.cmd.value_invalid",
        ),
        (
            "radius",
            json!({"object": line, "line": [0.0, 9.0]}),
            "db.cmd.value_invalid",
        ),
        (
            "angular",
            json!({"angle": {"mode": "lines", "first": line, "second": radius}, "line": [1.0, 1.0]}),
            "db.cmd.value_invalid",
        ),
        (
            "continue",
            json!({"base": on_circle["ids"][0], "points": [[1.0, 1.0]]}),
            "db.cmd.value_invalid",
        ),
        (
            "style",
            json!({"name": "a", "text_height": 0.0}),
            "db.cmd.value_invalid",
        ),
        ("style", json!({"name": "a|b"}), "db.cmd.name_invalid"),
        (
            "style",
            json!({"name": "a", "precision": 9}),
            "cmd.params.invalid",
        ),
    ] {
        let command = format!("draftbuilder.dimension.{command}");
        let error = env.invoke(&command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
    }
    assert_eq!(state(&env.document.snapshot()), before);
}

#[test]
fn the_standard_style_takes_the_dimensions_that_name_none() {
    let mut env = drawing();
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]}, "line": [15.0, 10.0]}),
    );
    let styled = |env: &Env| dimensions(env)[0][field::STYLE].is_some();
    assert!(!styled(&env));
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.style",
        json!({"name": "Plan"}),
    );
    assert!(!styled(&env), "another style takes none");
    run_and_replay(
        &mut env,
        "draftbuilder.dimension.style",
        json!({"name": "standard", "overall_scale": 50.0}),
    );
    assert!(styled(&env));
}

#[test]
fn an_ordinate_is_typed_from_the_current_origin_and_survives_dxf() {
    let mut env = drawing();
    line(&mut env, [10.0, 0.0], [30.0, 40.0]);
    env.run(
        "draftbuilder.precision.ucs",
        json!({"mode": "origin", "origin": [10.0, 0.0]}),
    );
    type_lines(&env, &["DOR", "20,40", "y", "20,80"]);
    type_lines(&env, &["DIMORDINATE", "20,40", "22,80"]);
    assert_eq!(all_measured(&env), [40.0, 10.0]);
    let path = env.path("ordinate.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("ordinate.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(all_measured(&read), [40.0, 10.0]);
}

#[test]
fn an_arc_length_follows_its_arc_and_survives_dxf() {
    let mut env = drawing();
    let arc = draw(
        &mut env,
        "arc",
        json!({"shape": {"method": "start_center_end", "center": [0.0, 0.0], "start": [10.0, 0.0], "end": [0.0, 10.0]}}),
    );
    let bulge = json!({"vertices": [
        {"point": [100.0, 0.0]}, {"point": [120.0, 0.0], "bulge": 1.0}, {"point": [120.0, 20.0]}
    ]});
    let polyline = draw(&mut env, "polyline", bulge);
    let name = "draftbuilder.dimension.arc_length";
    run_and_replay(&mut env, name, json!({"object": arc, "line": [10.0, 10.0]}));
    run_and_replay(
        &mut env,
        name,
        json!({"object": polyline, "line": [135.0, 10.0]}),
    );
    let quarter = (FRAC_PI_2 * 10.0 * 1e6).round() / 1e6;
    let half = (PI * 10.0 * 1e6).round() / 1e6;
    assert_eq!(all_measured(&env), [quarter, half]);
    let path = env.path("arc.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("arc.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(all_measured(&read), [quarter, half]);
    // The dimension refers to the arc, not to where the arc was.
    env.run(
        "draftbuilder.modify.scale",
        json!({"objects": [arc], "base": [0.0, 0.0], "factor": 2.0}),
    );
    close(all_measured(&env)[0], (PI * 10.0 * 1e6).round() / 1e6);
    // A line has no arc length.
    let straight = line(&mut env, [0.0, 0.0], [5.0, 0.0]);
    let params = json!({"object": straight, "line": [1.0, 1.0]});
    assert!(env.invoke(name, params).is_err());
}
