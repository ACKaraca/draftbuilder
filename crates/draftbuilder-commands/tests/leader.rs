//! Multi-leaders: making and editing them, their styles, the typed forms, undo and redo, texts found and
//! replaced, annotation scales, and the round trip through DXF.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_command::{CommandLine, Submitted, Target};
use arc_doc::Value;
use arc_draft::leader::{MULTILEADER, multi};
use arc_draft::style::LEADER_STYLE;
use arc_draft::types::{f64_at, text_at};
use common::Env;
use serde_json::{Value as Json, json};

const KEYS: [&str; 2] = [MULTILEADER, LEADER_STYLE];
const CREATE: &str = "draftbuilder.leader.create";
const EDIT: &str = "draftbuilder.leader.edit";
const STYLE: &str = "draftbuilder.leader.style";

fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env.session.units = vec![
        *arc_base::Unit::by_name("millimeter").unwrap(),
        *arc_base::Unit::by_name("degree").unwrap(),
    ];
    env
}

/// The stored values of the objects of the types, in creation order.
fn state(env: &Env) -> Vec<(String, Vec<Option<Value>>)> {
    let snapshot = env.document.snapshot();
    KEYS.iter()
        .flat_map(|key| snapshot.iter_type(key).unwrap())
        .map(|(_, o)| (o.id.to_string(), o.values.clone()))
        .collect()
}

/// Runs the command and checks that undo and redo give the exact content.
fn replay(env: &mut Env, command: &str, params: Json) -> Json {
    let before = state(env);
    let result = env.run(command, params);
    let after = state(env);
    assert_ne!(before, after, "{command}");
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(state(env), before, "undo of {command}");
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(state(env), after, "redo of {command}");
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

fn fail(env: &mut Env, command: &str, params: Json) -> &'static str {
    let before = state(env);
    let code = env.invoke(command, params).unwrap_err().code();
    assert_eq!(state(env), before);
    code
}

/// The drawing after a save to DXF and an open.
fn reopened(env: &mut Env) -> Env {
    let path = env.path("a.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let mut read = Env::new();
    let path = read.write("a.dxf", &std::fs::read(&path).unwrap());
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    read
}

/// The stored values of the only multi-leader.
fn leader(env: &Env) -> Vec<Option<Value>> {
    let snapshot = env.document.snapshot();
    let mut all = snapshot.iter_type(MULTILEADER).unwrap();
    let values = all.next().unwrap().1.values.clone();
    assert!(all.next().is_none());
    values
}

fn position(env: &Env) -> [f64; 2] {
    match leader(env)[multi::POSITION] {
        Some(Value::Point2(p)) => [p.x, p.y],
        _ => panic!("no position"),
    }
}

fn arrows(env: &Env) -> Vec<Vec<[f64; 2]>> {
    let Some(Value::List(lines)) = &leader(env)[multi::LEADERS] else {
        panic!("no lines")
    };
    let points = |line: &Value| match line {
        Value::List(points) => points
            .iter()
            .map(|p| match p {
                Value::Point2(p) => [p.x, p.y],
                _ => panic!("no point"),
            })
            .collect(),
        _ => panic!("no line"),
    };
    lines.iter().map(points).collect()
}

/// A leader from the origin to a text on its right, in a style with a landing of 5.
fn made() -> (Env, String) {
    let mut env = drawing();
    let style = json!({"name": "Notes", "text_height": 3.0, "arrow_size": 2.0, "landing": 5.0});
    replay(&mut env, STYLE, style);
    let params = json!({"leaders": [[[0.0, 0.0]]], "landing": [20.0, 30.0], "lines": ["Steel", "S235"],
        "style": "notes"});
    let id = replay(&mut env, CREATE, params)["ids"][0].clone();
    (env, id.as_str().unwrap().to_owned())
}

#[test]
fn a_leader_is_made_edited_and_saved() {
    let (mut env, id) = made();
    assert_eq!(position(&env), [25.0, 30.0]);
    assert_eq!(text_at(&leader(&env), multi::TEXT), Some("Steel\nS235"));

    let add = json!({"object": id, "add": [[[0.0, 60.0], [10.0, 50.0]]]});
    replay(&mut env, EDIT, add);
    let params = json!({"objects": [id], "grip": [10.0, 50.0], "to": [12.0, 48.0]});
    replay(&mut env, "draftbuilder.modify.grip", params);
    assert_eq!(
        arrows(&env),
        [vec![[0.0, 0.0]], vec![[0.0, 60.0], [12.0, 48.0]]]
    );
    let read = reopened(&mut env);
    assert_eq!(arrows(&read), arrows(&env));
    assert_eq!(position(&read), position(&env));
    assert_eq!(text_at(&leader(&read), multi::TEXT), Some("Steel\nS235"));

    replay(
        &mut env,
        EDIT,
        json!({"object": id, "remove": [[1.0, 1.0]]}),
    );
    assert_eq!(arrows(&env), [vec![[0.0, 60.0], [12.0, 48.0]]]);
    // The last line stays.
    let last = json!({"object": id, "remove": [[1.0, 1.0]]});
    assert_eq!(fail(&mut env, EDIT, last), "db.cmd.value_invalid");
}

#[test]
fn a_block_is_shown_in_place_of_a_text() {
    let mut env = drawing();
    let shape = json!({"shape": {"mode": "center", "center": [0.0, 0.0], "radius": 2.0}});
    let circle = env.run("draftbuilder.draw.circle", shape)["ids"][0].clone();
    let block = json!({"name": "Mark", "base": [0.0, 0.0], "objects": [circle]});
    env.run("draftbuilder.block.define", block);
    let mut params = json!({"leaders": [[[50.0, 0.0]]], "landing": [20.0, 0.0], "block": "Mark",
        "block_scale": 2.0});
    replay(&mut env, CREATE, params.clone());
    // The arrow is on the right, so the block is on the left.
    assert!(position(&env)[0] <= 20.0);
    let read = reopened(&mut env);
    assert_eq!(f64_at(&leader(&read), multi::BLOCK_SCALE), Some(2.0));
    assert!(matches!(
        leader(&read)[multi::BLOCK],
        Some(Value::Reference(_))
    ));
    params["lines"] = json!(["both"]);
    assert_eq!(fail(&mut env, CREATE, params), "db.cmd.params_conflict");
}

#[test]
fn leaders_are_typed() {
    let env = drawing();
    type_lines(&env, &["MLEADERSTYLE", "Notes", "2.5", "2", "0"]);
    type_lines(&env, &["MLD", "0,0", "10,10", "One", "Two", ""]);
    assert_eq!(position(&env), [10.0, 10.0]);
    assert_eq!(text_at(&leader(&env), multi::TEXT), Some("One\nTwo"));
    let id = state(&env)[0].0.clone();
    type_lines(&env, &["MLEADEREDIT", &id, "add", "0,20"]);
    type_lines(&env, &["MLE", &id, "r", "1,1"]);
    assert_eq!(arrows(&env), [vec![[0.0, 20.0]]]);
    type_lines(&env, &["TEXTEDIT", &id, "Three", ""]);
    assert_eq!(text_at(&leader(&env), multi::TEXT), Some("Three"));
}

#[test]
fn the_text_is_found_and_the_leader_can_be_annotative() {
    let (mut env, id) = made();
    let params = json!({"find": "S235", "replace": "S355"});
    let found = replay(&mut env, "draftbuilder.text.find", params);
    assert_eq!(found["replaced"], 1);
    let params = json!({"objects": [id], "add": [50.0, 100.0]});
    replay(&mut env, "draftbuilder.annotation.scale", params);
    let read = reopened(&mut env);
    for env in [&env, &read] {
        assert_eq!(text_at(&leader(env), multi::TEXT), Some("Steel\nS355"));
        assert_eq!(leader(env)[multi::ANNOTATIVE], Some(Value::Bool(true)));
        assert_eq!(leader(env)[multi::SCALES], leader(&read)[multi::SCALES]);
    }
    assert!(
        (f64_at(&leader(&read), multi::BLOCK_SCALE).unwrap()
            - f64_at(&leader(&env), multi::BLOCK_SCALE).unwrap())
        .abs()
            < 1e-9
    );
}

#[test]
fn wrong_values_are_refused() {
    let (mut env, id) = made();
    let base = json!({"leaders": [[[0.0, 0.0]]], "landing": [20.0, 30.0], "lines": ["A"]});
    for (field, value, code) in [
        ("leaders", json!([]), "cmd.params.invalid"),
        ("leaders", json!([[]]), "db.cmd.value_invalid"),
        ("landing", json!([0.0, 0.0]), "db.cmd.value_invalid"),
        ("lines", json!([" "]), "db.cmd.value_invalid"),
        ("style", json!("None"), "db.cmd.style_unknown"),
    ] {
        let mut params = base.clone();
        params[field] = value;
        assert_eq!(fail(&mut env, CREATE, params), code, "{field}");
    }
    assert_eq!(
        fail(&mut env, EDIT, json!({"object": id})),
        "db.cmd.nothing_to_change"
    );
    let style = json!({"name": "Notes", "text_height": 0.0});
    assert_eq!(fail(&mut env, STYLE, style), "db.cmd.value_invalid");
}
