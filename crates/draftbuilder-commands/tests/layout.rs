//! Layouts and viewports: making, renaming and deleting a layout, the view and the scale of a viewport,
//! the plot of a layout, undo and redo of the exact content, the typed forms, the round trip through DXF,
//! and what the commands refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::ObjectId;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::layout::{LAYOUT, VIEWPORT, view, viewport};
use arc_draft::types::{ENTITIES, SPACE, f64_at};
use common::{Env, name_of};
use serde_json::{Value, json};

const EDIT: &str = "draftbuilder.layout.edit";
const MVIEW: &str = "draftbuilder.viewport.create";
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

type Content = (Option<ObjectId>, Vec<Option<Stored>>);

/// Every space, layout, viewport and entity with its owner and its stored values, by identifier.
fn state(snapshot: &Snapshot) -> BTreeMap<ObjectId, Content> {
    ENTITIES
        .iter()
        .chain(&[SPACE, LAYOUT, VIEWPORT])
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

fn id_of(value: &Value) -> ObjectId {
    value.as_str().unwrap().parse().unwrap()
}

/// The names of the spaces, and the number of viewports.
fn sheets(env: &Env) -> (Vec<String>, usize) {
    let snapshot = env.document.snapshot();
    let spaces = snapshot.iter_type(SPACE).unwrap();
    let mut names: Vec<_> = spaces
        .filter_map(|(_, o)| name_of(&snapshot, o.id))
        .collect();
    names.sort();
    (names, snapshot.iter_type(VIEWPORT).unwrap().count())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

/// The page of an SVG and the points of its paths, in page millimeters.
fn plot(env: &mut Env, layout: &str) -> (Value, Vec<[f64; 2]>) {
    let path = env.path("sheet.svg");
    let result = env.run(PLOT, json!({"path": path, "layout": layout}));
    let svg = std::fs::read_to_string(path).unwrap();
    let strokes = svg.split("<path").skip(1);
    let points = strokes
        .filter(|tag| tag.contains("stroke-width"))
        .filter_map(|tag| tag.split(" d=\"").nth(1)?.split('"').next())
        .flat_map(|data| {
            let numbers: Vec<f64> = data
                .split(|c: char| c.is_ascii_alphabetic() || c == ' ' || c == ',')
                .filter_map(|n| n.parse().ok())
                .collect();
            numbers
                .chunks_exact(2)
                .map(|c| [c[0], c[1]])
                .collect::<Vec<_>>()
        })
        .collect();
    (result, points)
}

fn width(points: &[[f64; 2]]) -> f64 {
    let xs = || points.iter().map(|p| p[0]);
    xs().fold(f64::MIN, f64::max) - xs().fold(f64::MAX, f64::min)
}

#[test]
fn a_layout_is_made_renamed_and_deleted_with_its_viewports() {
    let mut env = drawing();
    let model = sheets(&env).0;
    let made = run_and_replay(
        &mut env,
        EDIT,
        json!({"operation": {"action": "new", "name": "Plan"}}),
    );
    run_and_replay(&mut env, MVIEW, json!({"layout": "plan"}));
    let renamed = json!({"operation": {"action": "rename", "name": "PLAN", "new_name": "Ground"}});
    let renamed = run_and_replay(&mut env, EDIT, renamed);
    assert_eq!(made, renamed);
    assert!(sheets(&env).0.contains(&"Ground".to_owned()));
    // Another case of its own name is not taken.
    let case = json!({"operation": {"action": "rename", "name": "Ground", "new_name": "GROUND"}});
    run_and_replay(&mut env, EDIT, case);
    // What is drawn on the layout goes with it.
    env.run(
        "core.draft.entity.create",
        json!({"owner": made["space"], "geometry": {"kind": "point", "position": [5.0, 5.0]}}),
    );
    let drawn = state(&env.document.snapshot()).len();
    run_and_replay(
        &mut env,
        EDIT,
        json!({"operation": {"action": "delete", "name": "Ground"}}),
    );
    assert_eq!(sheets(&env), (model, 0));
    // The space, its settings, the viewport and the point.
    assert_eq!(state(&env.document.snapshot()).len(), drawn - 4);
}

#[test]
fn a_viewport_shows_the_drawing_fitted_or_at_the_scale_given() {
    let mut env = drawing();
    let a3 = json!({"operation": {"action": "new", "name": "Plan", "paper": "a3"}});
    env.run(EDIT, a3);
    // 20 m across the 400 mm between the margins is 1:50.
    let fitted = run_and_replay(&mut env, MVIEW, json!({"layout": "Plan"}));
    assert!(near(fitted["scale"].as_f64().unwrap(), 50.0), "{fitted}");
    let shown = view(&env.document.snapshot(), id_of(&fitted["id"])).unwrap();
    let corner = shown.transform * arc_base::math::Point2::new(20.0, 5.0);
    assert!(near(corner.x, 410.0) && near(corner.y, 148.5), "{corner}");
    let (result, points) = plot(&mut env, "Plan");
    assert_eq!(result["page"], json!([420.0, 297.0]));
    assert!((width(&points) - 400.0).abs() < 1e-3, "{points:?}");

    env.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Detail"}}),
    );
    let detail = json!({
        "layout": "Detail", "scale": 20.0,
        "sheet": [[110.0, 110.0], [10.0, 10.0]], "window": [[4.0, 1.0], [0.0, -1.0]]
    });
    let made = run_and_replay(&mut env, MVIEW, detail);
    let snapshot = env.document.snapshot();
    let object = snapshot
        .get(snapshot.resolve(id_of(&made["id"])).unwrap())
        .unwrap();
    assert_eq!(f64_at(&object.values, viewport::WIDTH), Some(100.0));
    assert_eq!(f64_at(&object.values, viewport::SCALE), Some(0.05));
    // The lower left corner of the wall, 2 m left of the middle, is 100 mm left of (60, 60): the 100 mm
    // wide window cuts the lower wall to its own width.
    let (_, points) = plot(&mut env, "Detail");
    assert!((width(&points) - 100.0).abs() < 1e-3, "{points:?}");
}

#[test]
fn the_typed_forms_make_a_sheet_and_plot_it() {
    let env = drawing();
    type_lines(&env, &["LAYOUT", "New", "Ground floor", "A3", "Landscape"]);
    type_lines(
        &env,
        &["MVIEW", "Ground floor", "Window", "0,0", "20,10", "100"],
    );
    let path = env.path("typed.pdf");
    type_lines(&env, &["PLOT", "Layout", "Ground floor", &path]);
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"));
    type_lines(&env, &["LAYOUT", "Rename", "Ground floor", "Upper floor"]);
    assert_eq!(sheets(&env).1, 1);
    type_lines(&env, &["LAYOUT", "Delete", "Upper floor"]);
    assert_eq!(sheets(&env).1, 0);
}

#[test]
fn a_saved_drawing_opens_with_its_sheets() {
    let mut env = drawing();
    env.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Plan", "paper": "a3"}}),
    );
    env.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Gone"}}),
    );
    env.run(MVIEW, json!({"layout": "Gone"}));
    env.run(MVIEW, json!({"layout": "Plan", "scale": 100.0}));
    let (_, before) = plot(&mut env, "Plan");
    let path = env.path("sheets.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));

    let mut opened = Env::new();
    let bytes = std::fs::read(&path).unwrap();
    let path = opened.write("sheets.dxf", &bytes);
    opened.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(sheets(&opened), (sheets(&env).0, 2));
    let (result, after) = plot(&mut opened, "Plan");
    assert_eq!(result["page"], json!([420.0, 297.0]));
    assert!((width(&after) - width(&before)).abs() < 1e-3);
    assert!((width(&after) - 200.0).abs() < 1e-3, "{after:?}");

    // A layout that came with a file and was deleted is not in the file saved after it.
    opened.run(
        EDIT,
        json!({"operation": {"action": "delete", "name": "Gone"}}),
    );
    opened.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let mut again = Env::new();
    let path = again.write("sheets.dxf", &std::fs::read(&path).unwrap());
    again.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(sheets(&again), (sheets(&opened).0, 1));
}

#[test]
fn what_the_commands_refuse_changes_nothing() {
    let mut env = drawing();
    env.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Plan"}}),
    );
    env.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Other"}}),
    );
    let before = env.document.snapshot().revision();
    let path = env.path("refused.pdf");
    let refused = [
        (
            EDIT,
            json!({"operation": {"action": "new", "name": "PLAN"}}),
            "db.cmd.name_taken",
        ),
        (
            EDIT,
            json!({"operation": {"action": "new", "name": "Model"}}),
            "db.cmd.name_taken",
        ),
        (
            EDIT,
            json!({"operation": {"action": "new", "name": "a/b"}}),
            "db.cmd.name_invalid",
        ),
        (
            EDIT,
            json!({"operation": {"action": "rename", "name": "Plan", "new_name": "other"}}),
            "db.cmd.name_taken",
        ),
        (
            EDIT,
            json!({"operation": {"action": "delete", "name": "Model"}}),
            "db.cmd.layout_unknown",
        ),
        (MVIEW, json!({"layout": "None"}), "db.cmd.layout_unknown"),
        (
            MVIEW,
            json!({"layout": "Plan", "scale": 0.0}),
            "db.cmd.value_invalid",
        ),
        (
            MVIEW,
            json!({"layout": "Plan", "sheet": [[0.0, 0.0], [0.0, 9.0]]}),
            "db.cmd.value_invalid",
        ),
        (
            PLOT,
            json!({"path": path, "layout": "None"}),
            "db.cmd.layout_unknown",
        ),
        (
            PLOT,
            json!({"path": path, "layout": "Plan", "paper": "a0"}),
            "db.cmd.value_invalid",
        ),
    ];
    for (command, params, code) in refused {
        let error = env.invoke(command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
    }
    assert_eq!(env.document.snapshot().revision(), before);
    assert!(!std::path::Path::new(&path).exists());

    let mut empty = Env::new();
    empty.run("draftbuilder.drawing.new", json!({"unit": "meter"}));
    empty.run(
        EDIT,
        json!({"operation": {"action": "new", "name": "Plan"}}),
    );
    let error = empty.invoke(MVIEW, json!({"layout": "Plan"})).unwrap_err();
    assert_eq!(error.code(), "db.cmd.nothing_drawn");
}
