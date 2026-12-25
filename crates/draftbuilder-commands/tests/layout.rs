//! Layouts and viewports: making, renaming and deleting a layout, the view and the scale of a viewport,
//! the plot of a layout, undo and redo of the exact content, the typed forms, the round trip through DXF,
//! and what the commands refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::ObjectId;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::layout::{LAYOUT, VIEWPORT, settings, view, viewport};
use arc_draft::types::{ENTITIES, SPACE, f64_at};
use common::{Env, name_of};
use draftbuilder_commands::{current_space, model_space};
use serde_json::{Value, json};

const EDIT: &str = "draftbuilder.layout.edit";
const MVIEW: &str = "draftbuilder.viewport.create";
const PLOT: &str = "draftbuilder.plot.file";
const SETUP: &str = "draftbuilder.layout.page_setup";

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

fn owner(env: &Env, id: &Value) -> Option<ObjectId> {
    let snapshot = env.document.snapshot();
    let handle = snapshot.resolve(id_of(id)).unwrap();
    snapshot.get(handle).unwrap().header.owner
}

fn set(name: &str) -> Value {
    json!({"operation": {"action": "set", "name": name}})
}

#[test]
fn commands_draw_and_select_on_the_current_layout() {
    let mut env = drawing();
    let model = env.space();
    let made = env.run(EDIT, json!({"operation": {"action": "new", "name": "A"}}));
    let sheet = id_of(&made["space"]);
    let current = |env: &Env| current_space(&env.document.snapshot()).unwrap();
    assert_eq!(current(&env), model, "a new layout is not made current");

    env.run(EDIT, set("a"));
    assert_eq!(current(&env), sheet);
    let points = json!({"points": [[10.0, 10.0], [50.0, 10.0]]});
    let line = env.run("draftbuilder.draw.line", points);
    assert_eq!(owner(&env, &line["ids"][0]), Some(sheet));
    let last = draftbuilder_commands::last_objects(&env.document.snapshot());
    assert_eq!(last, [id_of(&line["ids"][0])]);
    let region = json!({"first": [-1.0, -1.0], "second": [100.0, 100.0]});
    let found = env.run("draftbuilder.select.window", region);
    assert_eq!(found["objects"], line["ids"], "only what lies on the sheet");

    // Undo returns to the space a change was made in, redo goes there again.
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(current(&env), sheet);
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(current(&env), model);
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(current(&env), sheet);

    env.run(EDIT, set("Model"));
    assert_eq!(current(&env), model);
    env.run(EDIT, set("A"));
    run_and_replay(
        &mut env,
        EDIT,
        json!({"operation": {"action": "delete", "name": "A"}}),
    );
    assert_eq!(current(&env), model, "the current layout is gone");
}

#[test]
fn the_typed_forms_go_to_a_layout_and_place_a_viewport_on_it() {
    let mut env = drawing();
    env.run(EDIT, json!({"operation": {"action": "new", "name": "A"}}));
    type_lines(&env, &["LAYOUT", "set", "A"]);
    // Typed lengths are read in the unit of the current space, on a sheet the millimeter.
    env.session.units = draftbuilder_commands::script::session_units(&env.document.snapshot());
    type_lines(&env, &["MVIEW", "sheet", "20,20", "120,70", "fit"]);
    let snapshot = env.document.snapshot();
    let (_, made) = snapshot.iter_type(VIEWPORT).unwrap().next().unwrap();
    assert!(near(f64_at(&made.values, viewport::WIDTH).unwrap(), 100.0));
    assert!(near(f64_at(&made.values, viewport::HEIGHT).unwrap(), 50.0));
    type_lines(&env, &["LAYOUT", "s", "Model"]);
    assert_eq!(
        current_space(&env.document.snapshot()),
        model_space(&env.document.snapshot())
    );
}

#[test]
fn a_page_setup_changes_the_plotted_page_and_nothing_it_is_not_given() {
    let mut env = drawing();
    env.run(EDIT, json!({"operation": {"action": "new", "name": "A"}}));
    env.run(MVIEW, json!({"layout": "A", "scale": 100.0}));
    let page = |env: &mut Env| plot(env, "A").0["page"].clone();
    assert_eq!(page(&mut env), json!([297.0, 210.0]));

    run_and_replay(&mut env, SETUP, json!({"layout": "a", "paper": "a3"}));
    assert_eq!(page(&mut env), json!([420.0, 297.0]), "still across");
    run_and_replay(
        &mut env,
        SETUP,
        json!({"layout": "A", "orientation": "portrait"}),
    );
    assert_eq!(page(&mut env), json!([297.0, 420.0]), "the same paper");

    // The sheet at half its size; then the window of 40 mm that cuts the wall of 200 mm.
    let (_, full) = plot(&mut env, "A");
    run_and_replay(&mut env, SETUP, json!({"layout": "A", "scale": 2.0}));
    let (_, half) = plot(&mut env, "A");
    assert!((width(&full) / width(&half) - 2.0).abs() < 1e-6);
    let window = json!({"kind": "window", "corners": [[60.0, 200.0], [20.0, 10.0]]});
    run_and_replay(
        &mut env,
        SETUP,
        json!({"layout": "A", "scale": 1.0, "area": window}),
    );
    let snapshot = env.document.snapshot();
    let (_, sheet) = snapshot.iter_type(LAYOUT).unwrap().next().unwrap();
    let corner = |index: usize| sheet.values[index].clone();
    let point = |x, y| Some(Stored::Point2(arc_base::math::Point2::new(x, y)));
    assert_eq!(corner(settings::WINDOW_MIN), point(20.0, 10.0));
    assert_eq!(corner(settings::WINDOW_MAX), point(60.0, 200.0));

    // A saved drawing keeps the setup.
    let of = |env: &Env| {
        let snapshot = env.document.snapshot();
        let (_, sheet) = snapshot.iter_type(LAYOUT).unwrap().next().unwrap();
        sheet.values.clone()
    };
    let setup = json!({"layout": "A", "margin": 5.0, "scale": 2.0});
    run_and_replay(&mut env, SETUP, setup);
    let path = env.path("setup.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let mut opened = Env::new();
    let path = opened.write("setup.dxf", &std::fs::read(&path).unwrap());
    opened.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    assert_eq!(of(&opened), of(&env));

    // Margins that leave no room are refused by the document.
    let before = state(&env.document.snapshot());
    let wide = json!({"layout": "A", "margin": 150.0});
    assert!(env.invoke(SETUP, wide).is_err());
    assert_eq!(state(&env.document.snapshot()), before);
}

#[test]
fn a_page_setup_of_a_sheet_in_inches_is_in_millimeters() {
    let mut env = drawing();
    env.run(
        "core.draft.layout.create",
        json!({"name": "A", "unit": "inch", "paper_width": 8.5, "paper_height": 11.0,
               "orientation": "landscape"}),
    );
    env.run(SETUP, json!({"layout": "A", "paper": "a3", "margin": 25.4}));
    let snapshot = env.document.snapshot();
    let (_, sheet) = snapshot.iter_type(LAYOUT).unwrap().next().unwrap();
    assert!(near(
        f64_at(&sheet.values, settings::MARGIN_TOP).unwrap(),
        1.0
    ));
    let page = &plot(&mut env, "A").0["page"];
    assert!(near(page[0].as_f64().unwrap(), 420.0), "{page}");
    assert!(near(page[1].as_f64().unwrap(), 297.0), "{page}");
}

#[test]
fn the_layouts_of_a_drawing_are_the_pages_of_one_pdf() {
    let mut env = drawing();
    for (name, paper) in [("Plan", "a3"), ("Detail", "a4")] {
        let operation = json!({"action": "new", "name": name, "paper": paper});
        env.run(EDIT, json!({"operation": operation}));
    }
    let path = env.path("set.pdf");
    let both = json!({"path": path, "layouts": ["Detail", "Plan"]});
    let result = env.run(PLOT, both);
    assert_eq!(result["pages"], json!(2));
    assert_eq!(result["page"], json!([297.0, 210.0]), "in the order given");
    let pdf = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
    assert!(pdf.contains("/Count 2") && pdf.contains("/Outlines"));

    // Typed: a setup that keeps all but the paper, then every layout in the order they were made.
    type_lines(
        &env,
        &["PAGESETUP", "Plan", "a2", "keep", "keep", "keep", "keep"],
    );
    let path = env.path("typed.pdf");
    type_lines(&env, &["PLOT", "layouts", &path]);
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"));
    assert_eq!(plot(&mut env, "Plan").0["page"], json!([594.0, 420.0]));
}

#[test]
fn what_a_page_setup_and_a_plot_of_several_layouts_refuse() {
    let mut env = drawing();
    for name in ["Plan", "Other"] {
        env.run(EDIT, json!({"operation": {"action": "new", "name": name}}));
    }
    let before = env.document.snapshot().revision();
    let path = env.path("refused.pdf");
    let refused = [
        (
            SETUP,
            json!({"layout": "None", "paper": "a3"}),
            "db.cmd.layout_unknown",
        ),
        (SETUP, json!({"layout": "Plan"}), "db.cmd.nothing_to_change"),
        (
            SETUP,
            json!({"layout": "Plan", "margin": -1.0}),
            "db.cmd.value_invalid",
        ),
        (
            SETUP,
            json!({"layout": "Plan", "scale": 0.0}),
            "db.cmd.value_invalid",
        ),
        (
            PLOT,
            json!({"path": path, "layouts": ["Plan", "None"]}),
            "db.cmd.layout_unknown",
        ),
        (
            PLOT,
            json!({"path": path, "layouts": ["Plan"], "layout": "Other"}),
            "db.cmd.value_invalid",
        ),
        (
            PLOT,
            json!({"path": env.path("refused.svg"), "layouts": ["Plan", "Other"]}),
            "db.cmd.value_invalid",
        ),
    ];
    for (command, params, code) in refused {
        let error = env.invoke(command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
    }
    assert_eq!(env.document.snapshot().revision(), before);
    assert!(!std::path::Path::new(&path).exists());
}

#[test]
fn layouts_are_listed_in_the_order_they_were_made() {
    let mut env = drawing();
    // Not in alphabetical order; the identifiers of the spaces are random, so ten tell them apart.
    let made: Vec<String> = (0..10).rev().map(|n| format!("Sheet {n}")).collect();
    for name in &made {
        env.run(EDIT, json!({"operation": {"action": "new", "name": name}}));
    }
    let names = draftbuilder_commands::layout::names(&env.document.snapshot());
    assert_eq!(names, made);
}
