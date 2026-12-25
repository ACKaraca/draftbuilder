//! Annotation scales: new texts and dimensions at paper size, OBJECTSCALE with undo and redo of the exact
//! content, what the model space, a selection and a viewport show at a scale, the scales in a DXF file, and
//! what is refused.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::math::Point2;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{FieldPath, Txn, Value as Stored};
use arc_draft::annotation::Representation;
use arc_draft::dimension::DIMENSION;
use arc_draft::layout::{VIEWPORT, viewport};
use arc_draft::text::{RICH_TEXT, TEXT, field};
use arc_draft::types::{SPACE, f64_at};
use common::{Env, reasons};
use serde_json::{Value, json};

const SCALE: &str = "draftbuilder.annotation.scale";
const SET: &str = "draftbuilder.settings.set";
const PLOT: &str = "draftbuilder.plot.file";
const MVIEW: &str = "draftbuilder.viewport.create";

fn set(env: &mut Env, name: &str, value: Value) {
    env.run(SET, json!({"name": name, "value": value}));
}

/// A new drawing whose current annotation scale is 1:`n`.
fn drawing(unit: &str, n: f64) -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": unit}));
    env.session.units = vec![*arc_base::Unit::by_name(unit).unwrap()];
    set(&mut env, "annotation.scale.current", json!(n));
    env
}

fn text(env: &mut Env, height: f64) -> Value {
    let params = json!({"lines": ["Wall"], "position": [100.0, 200.0], "height": height});
    env.run("draftbuilder.text.line", params)["ids"].clone()
}

/// The stored values of the texts, dimensions, viewports and spaces.
fn state(env: &Env) -> String {
    let snapshot = env.document.snapshot();
    let types = [TEXT, RICH_TEXT, DIMENSION, VIEWPORT, SPACE].into_iter();
    let objects = types.flat_map(|key| snapshot.iter_type(key).unwrap());
    let rows = objects.map(|(_, o)| (o.id, format!("{:?}", o.values)));
    format!("{:?}", rows.collect::<BTreeMap<_, _>>())
}

fn run_and_replay(env: &mut Env, command: &str, params: Value) {
    let before = state(env);
    env.run(command, params);
    let after = state(env);
    assert_ne!(before, after);
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(state(env), before, "undo of {command}");
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(state(env), after, "redo of {command}");
}

/// The plotted paths of the model space at 1:100, or of a layout.
fn plotted(env: &mut Env, layout: Option<&str>) -> Vec<String> {
    let path = env.path("page.svg");
    let mut params = json!({"path": path});
    match layout {
        Some(name) => params["layout"] = json!(name),
        None => {
            params["scale"] = json!(100.0);
            params["window"] = json!([[0.0, 0.0], [10000.0, 10000.0]]);
        }
    }
    env.run(PLOT, params);
    let svg = std::fs::read_to_string(path).unwrap();
    let paths = svg.split(" d=\"").skip(1);
    paths
        .map(|p| p.split('"').next().unwrap().to_owned())
        .collect()
}

/// The number of objects a window over everything selects.
fn selected(env: &mut Env) -> usize {
    let params = json!({"first": [-1e6, -1e6], "second": [1e6, 1e6]});
    let result = env.run("draftbuilder.select.window", params);
    result["objects"].as_array().unwrap().len()
}

#[test]
fn new_texts_have_their_paper_size_at_the_current_scale_only() {
    let mut plain = drawing("millimeter", 100.0);
    text(&mut plain, 250.0);
    let expected = plotted(&mut plain, None);
    assert!(!expected.is_empty());

    let mut env = drawing("millimeter", 100.0);
    set(&mut env, "annotation.new_objects", json!(true));
    let ids = text(&mut env, 2.5);
    assert_eq!(plotted(&mut env, None), expected);
    assert_eq!(selected(&mut env), 1);

    // A viewport has the scale it is made with; one without the scale of the text does not show it.
    for (name, n) in [("A", 100.0), ("B", 50.0)] {
        let operation = json!({"action": "new", "name": name});
        env.run("draftbuilder.layout.edit", json!({"operation": operation}));
        let window = json!([[0.0, 0.0], [5000.0, 5000.0]]);
        let params = json!({"layout": name, "scale": n, "window": window});
        env.run(MVIEW, params);
    }
    let sheets = ["A", "B"].map(|name| plotted(&mut env, Some(name)).len());
    assert!(sheets[0] > sheets[1], "{sheets:?}");

    set(&mut env, "annotation.scale.current", json!(50.0));
    assert_eq!(selected(&mut env), 0);
    assert!(plotted(&mut env, None).is_empty());
    run_and_replay(&mut env, SCALE, json!({"objects": ids, "add": [50.0]}));
    assert_eq!(selected(&mut env), 1);
    assert_eq!(plotted(&mut env, Some("B")).len(), sheets[0]);
}

#[test]
fn a_text_keeps_its_size_when_it_becomes_annotative_and_back() {
    let mut env = drawing("millimeter", 100.0);
    let ids = text(&mut env, 250.0);
    let rich = json!({"lines": ["Long note"], "position": [0.0, 5000.0], "width": 3000.0,
        "height": 250.0});
    env.run("draftbuilder.text.paragraph", rich);
    let snapshot = env.document.snapshot();
    let rich = snapshot.iter_type(RICH_TEXT).unwrap().next().unwrap().1.id;
    let before = plotted(&mut env, None);
    let objects = json!([ids[0], rich.to_string()]);
    run_and_replay(
        &mut env,
        SCALE,
        json!({"objects": objects, "annotative": true}),
    );
    let snapshot = env.document.snapshot();
    let values = &snapshot
        .get(snapshot.resolve(rich).unwrap())
        .unwrap()
        .values;
    assert_eq!(f64_at(values, field::HEIGHT), Some(2.5));
    assert_eq!(f64_at(values, field::WIDTH), Some(30.0));
    assert_eq!(plotted(&mut env, None), before);
    run_and_replay(
        &mut env,
        SCALE,
        json!({"objects": objects, "annotative": false}),
    );
    assert_eq!(plotted(&mut env, None), before);
}

#[test]
fn the_prompt_form_adds_a_scale() {
    let mut env = drawing("millimeter", 100.0);
    let ids = text(&mut env, 250.0);
    let id = ids[0].as_str().unwrap();
    let localized = BTreeMap::new();
    let mut line = CommandLine::new();
    let mut last = None;
    for (seed, text) in (5_000..).zip(["OBJECTSCALE", id, "add", "20"]) {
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
    for n in [20.0, 100.0] {
        set(&mut env, "annotation.scale.current", json!(n));
        assert_eq!(selected(&mut env), 1, "1:{n}");
    }
}

#[test]
fn refusals_change_nothing() {
    let mut env = drawing("millimeter", 100.0);
    set(&mut env, "annotation.new_objects", json!(true));
    let ids = text(&mut env, 2.5);
    let line = json!({"points": [[0.0, 0.0], [10.0, 0.0]]});
    let line = env.run("draftbuilder.draw.line", line)["ids"].clone();
    let before = state(&env);
    for (params, code) in [
        (
            json!({"objects": ids, "remove": [100.0]}),
            "db.cmd.annotation_last_scale",
        ),
        (json!({"objects": ids}), "db.cmd.nothing_to_change"),
        (
            json!({"objects": ids, "add": [0.0]}),
            "db.cmd.value_invalid",
        ),
        (
            json!({"objects": ids, "add": [5.0], "annotative": false}),
            "db.cmd.value_invalid",
        ),
        (
            json!({"objects": line, "add": [5.0]}),
            "draft.object.wrong_type",
        ),
    ] {
        let error = env.invoke(SCALE, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{params}");
    }
    assert_eq!(state(&env), before);
}

/// Saves the drawing and opens the file, changed by `change`, in a new document.
fn reopen(env: &mut Env, change: impl Fn(String) -> String) -> (Env, Value) {
    let path = env.path("scaled.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let text = change(std::fs::read_to_string(&path).unwrap());
    let mut opened = Env::new();
    let path = opened.write("scaled.dxf", text.as_bytes());
    let result = opened.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    (opened, result)
}

/// A drawing in meters with a text and a dimension of two scales, one with a place of its own, and a
/// viewport whose annotation scale is not its own scale.
fn scaled() -> Env {
    let mut env = drawing("meter", 100.0);
    set(&mut env, "annotation.new_objects", json!(true));
    let ids = text(&mut env, 0.0025);
    let measured = json!({"mode": "points", "first": [0.0, 0.0], "second": [5.0, 0.0]});
    let dimension = json!({"measured": measured, "line": [0.0, 2.0]});
    let made = env.run("draftbuilder.dimension.linear", dimension);
    // No command gives a scale a place of its own yet.
    let place = |id: &Value, position, text_position| {
        let id = id.as_str().unwrap().parse().unwrap();
        let own = Representation {
            scale: 0.01,
            position: Some(position),
            text_position,
        };
        let other = Representation {
            scale: 30f64.recip(),
            position: None,
            text_position: None,
        };
        let scales = Stored::List(vec![own.to_value(), other.to_value()]);
        let modify =
            move |txn: &mut Txn| txn.modify(id, FieldPath::new("scales"), Some(scales.clone()));
        env.document.submit(modify).wait().unwrap();
    };
    place(&ids[0], Point2::new(101.0, 203.0), None);
    let text = Some(Point2::new(2.0, 3.5));
    place(&made["ids"][0], Point2::new(0.0, 3.0), text);
    let operation = json!({"action": "new", "name": "A"});
    env.run("draftbuilder.layout.edit", json!({"operation": operation}));
    env.run(MVIEW, json!({"layout": "A"}));
    env
}

/// The annotation content by type, without identifiers.
fn content(env: &Env) -> Vec<String> {
    let snapshot = env.document.snapshot();
    let mut out = Vec::new();
    for key in [TEXT, DIMENSION] {
        let f = draftbuilder_io::annotation::fields(key).unwrap();
        for (_, o) in snapshot.iter_type(key).unwrap() {
            let shown = [f.annotative, f.scales].map(|i| o.values[i].clone());
            let text = (key == TEXT).then(|| {
                let place = o.values[field::POSITION].clone();
                (place, f64_at(&o.values, field::HEIGHT))
            });
            out.push(format!("{key} {shown:?} {text:?}"));
        }
    }
    for (_, o) in snapshot.iter_type(VIEWPORT).unwrap() {
        out.push(format!("{:?}", o.values[viewport::ANNOTATION_SCALE]));
    }
    out
}

#[test]
fn a_dxf_file_keeps_the_scales() {
    let mut env = scaled();
    let (mut opened, result) = reopen(&mut env, |text| text);
    assert!(!reasons(&result).iter().any(|r| r.contains("unreadable")));
    assert_eq!(content(&opened), content(&env));
    let get = json!({"name": "annotation.scale.current"});
    let current = opened.run("draftbuilder.settings.get", get);
    assert_eq!(current["value"], json!(100.0));
    let (again, _) = reopen(&mut opened, |text| {
        assert_eq!(text.matches("ARC_ANNOTATION_SCALES").count(), 1);
        text
    });
    assert_eq!(content(&again), content(&env));
}

#[test]
fn a_record_the_file_cannot_give_is_reported() {
    let mut env = scaled();
    let (opened, result) = reopen(&mut env, |text| {
        let version = "AcDbXrecord\r\n280\r\n1\r\n 90\r\n1\r\n";
        assert!(text.contains(version));
        text.replace(version, "AcDbXrecord\r\n280\r\n1\r\n 90\r\n2\r\n")
    });
    let code = "db.io.annotation_scales_unreadable";
    assert!(reasons(&result).iter().any(|r| r == code), "{result}");
    // The text has the one size its first scale gives it.
    let snapshot = opened.document.snapshot();
    let text = snapshot.iter_type(TEXT).unwrap().next().unwrap().1;
    let height = f64_at(&text.values, field::HEIGHT).unwrap();
    assert!((height - 0.25).abs() < 1e-9, "{height}");
}
