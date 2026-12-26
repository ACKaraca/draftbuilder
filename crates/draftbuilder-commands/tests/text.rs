//! The text commands: the typed and the prompt forms, undo and redo of the exact content, the
//! round trip through DXF, and what they refuse.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_base::ObjectId;
use arc_command::{CommandLine, Submitted, Target};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::style::TEXT_STYLE;
use arc_draft::text::{RICH_TEXT, TEXT, field, paragraphs_of};
use arc_draft::types::{f64_at, text_at};
use common::Env;
use serde_json::{Value, json};

fn drawing(unit: &str) -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": unit}));
    env.session.units = vec![
        *arc_base::Unit::by_name(unit).unwrap(),
        *arc_base::Unit::by_name("degree").unwrap(),
    ];
    env
}

type Values = Vec<Option<Stored>>;

/// Every text and text style with its stored values, by identifier.
fn state(snapshot: &Snapshot) -> BTreeMap<ObjectId, Values> {
    [TEXT, RICH_TEXT, TEXT_STYLE]
        .iter()
        .flat_map(|key| snapshot.iter_type(key).unwrap())
        .map(|(_, object)| (object.id, object.values.clone()))
        .collect()
}

/// The stored values of the texts of `key`, in creation order.
fn values(env: &Env, key: &str) -> Vec<Values> {
    let mut all: Vec<Values> = env
        .document
        .snapshot()
        .iter_type(key)
        .unwrap()
        .map(|(_, o)| o.values.clone())
        .collect();
    all.sort_by_key(|v| match v[arc_draft::types::entity::DRAW_ORDER] {
        Some(Stored::I64(order)) => order,
        _ => 0,
    });
    all
}

fn position(values: &Values) -> [f64; 2] {
    match values[field::POSITION] {
        Some(Stored::Point2(p)) => [p.x, p.y],
        _ => panic!("no position"),
    }
}

fn near(a: [f64; 2], b: [f64; 2]) {
    assert!(
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9,
        "{a:?} {b:?}"
    );
}

fn paragraphs(values: &Values) -> Vec<String> {
    paragraphs_of(values)
        .iter()
        .map(|p| p.runs.iter().map(|r| r.text.as_str()).collect())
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
fn each_command_undoes_and_redoes_its_exact_content() {
    let mut env = drawing("millimeter");
    run_and_replay(
        &mut env,
        "draftbuilder.text.style",
        json!({"name": "Notes", "font": "sans", "width_factor": 0.8, "oblique": 0.1}),
    );
    let text = run_and_replay(
        &mut env,
        "draftbuilder.text.line",
        json!({"lines": ["One", "Two"], "position": [1.0, 2.0], "height": 3.0, "style": "NOTES"}),
    );
    let rich = run_and_replay(
        &mut env,
        "draftbuilder.text.paragraph",
        json!({"lines": ["Alpha", "Beta"], "position": [0.0, 0.0], "width": 40.0}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.text.edit",
        json!({"object": text["ids"][0], "lines": ["Uno"]}),
    );
    run_and_replay(
        &mut env,
        "draftbuilder.text.edit",
        json!({"object": rich["ids"][0], "lines": ["Alpha", "Gamma", "Delta"]}),
    );
    // The name finds the style again, in any case, and only the value given changes.
    let style = run_and_replay(
        &mut env,
        "draftbuilder.text.style",
        json!({"name": "notes", "oblique": 0.2}),
    );
    assert_eq!(style["created"], json!(false));
    let styles = values(&env, TEXT_STYLE);
    assert_eq!(styles.len(), 1);
    assert_eq!(text_at(&styles[0], 0), Some("Notes"));
    assert_eq!(f64_at(&styles[0], 3), Some(0.8));
    assert_eq!(f64_at(&styles[0], 4), Some(0.2));
}

#[test]
fn text_lines_follow_each_other_across_the_rotation() {
    let mut env = drawing("millimeter");
    env.run(
        "draftbuilder.text.line",
        json!({"lines": ["a", "", "c"], "position": [10.0, 0.0], "height": 3.0,
               "rotation": std::f64::consts::FRAC_PI_2}),
    );
    let texts = values(&env, TEXT);
    // The empty line makes no text and keeps its place: 2 lines of 5 units, to the right.
    assert_eq!(texts.len(), 2);
    near(position(&texts[0]), [10.0, 0.0]);
    near(position(&texts[1]), [20.0, 0.0]);
}

#[test]
fn typed_text_keeps_words_that_are_options_and_remembers_the_height() {
    let env = drawing("millimeter");
    type_lines(
        &env,
        &[
            "TEXT",
            "j",
            "middle_center",
            "5,6",
            "4",
            "30",
            "undo",
            "Style s",
            "",
        ],
    );
    let texts = values(&env, TEXT);
    let contents: Vec<_> = texts
        .iter()
        .map(|v| text_at(v, field::CONTENT).unwrap())
        .collect();
    assert_eq!(contents, ["undo", "Style s"]);
    near(position(&texts[0]), [5.0, 6.0]);
    assert!((f64_at(&texts[0], field::HEIGHT).unwrap() - 4.0).abs() < 1e-9);
    assert!((f64_at(&texts[0], field::ROTATION).unwrap() - 30_f64.to_radians()).abs() < 1e-9);
    assert_eq!(texts[0][field::HALIGN], Some(Stored::Enum(1)));
    assert_eq!(texts[0][field::VALIGN], Some(Stored::Enum(2)));
    // Enter takes the last height and rotation.
    type_lines(&env, &["TEXT", "0,0", "", "", "again", ""]);
    let again = values(&env, TEXT).pop().unwrap();
    assert!((f64_at(&again, field::HEIGHT).unwrap() - 4.0).abs() < 1e-9);
    assert!((f64_at(&again, field::ROTATION).unwrap() - 30_f64.to_radians()).abs() < 1e-9);
}

#[test]
fn typed_paragraph_text_takes_its_width_and_place_from_the_corners() {
    let env = drawing("millimeter");
    type_lines(
        &env,
        &[
            "MTEXT",
            "10,10",
            "h",
            "5",
            "j",
            "bottom_right",
            "50,30",
            "first",
            "second",
            "",
        ],
    );
    let texts = values(&env, RICH_TEXT);
    assert_eq!(texts.len(), 1);
    assert_eq!(paragraphs(&texts[0]), ["first", "second"]);
    near(position(&texts[0]), [50.0, 10.0]);
    assert!((f64_at(&texts[0], field::WIDTH).unwrap() - 40.0).abs() < 1e-9);
    assert!((f64_at(&texts[0], field::HEIGHT).unwrap() - 5.0).abs() < 1e-9);
    assert_eq!(texts[0][field::ATTACHMENT], Some(Stored::Enum(8)));
    // Without the height option the last height applies.
    type_lines(&env, &["MTEXT", "0,0", "30,30", "again", ""]);
    let again = values(&env, RICH_TEXT).pop().unwrap();
    assert!((f64_at(&again, field::HEIGHT).unwrap() - 5.0).abs() < 1e-9);
}

#[test]
fn a_style_with_a_fixed_height_decides_the_height() {
    let mut env = drawing("millimeter");
    type_lines(&env, &["STYLE", "Fixed", "", "7", "1.5", "10"]);
    // No height is asked.
    type_lines(&env, &["TEXT", "s", "fixed", "0,0", "0", "a", "b", ""]);
    let texts = values(&env, TEXT);
    assert_eq!(f64_at(&texts[0], field::HEIGHT), Some(0.0));
    near(position(&texts[1]), [0.0, -7.0 * 5.0 / 3.0]);
    let error = env
        .invoke(
            "draftbuilder.text.line",
            json!({"lines": ["a"], "position": [0.0, 0.0], "height": 2.0, "style": "Fixed"}),
        )
        .unwrap_err();
    assert_eq!(error.code(), "db.cmd.value_invalid");
}

#[test]
fn editing_a_paragraph_text_keeps_the_format() {
    let mut env = drawing("millimeter");
    let owner = env.space().to_string();
    let run = |text: &str, bold: bool| json!({"text": text, "bold": bold});
    let created = env.run(
        "core.draft.rich_text.create",
        json!({"owner": owner, "position": [0.0, 0.0], "paragraphs": [
            {"runs": [run("mixed ", false), run("bold", true)]},
            {"alignment": "center", "runs": [run("old", true)]},
        ]}),
    );
    let before = paragraphs_of(&values(&env, RICH_TEXT)[0]);
    env.run(
        "draftbuilder.text.edit",
        json!({"object": created["id"], "lines": ["mixed bold", "new"]}),
    );
    let after = paragraphs_of(&values(&env, RICH_TEXT)[0]);
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1].alignment, before[1].alignment);
    assert_eq!(after[1].runs.len(), 1);
    assert_eq!(after[1].runs[0].text, "new");
    assert!(after[1].runs[0].bold);
}

#[test]
fn typed_edits_replace_a_line_or_every_paragraph() {
    let mut env = drawing("millimeter");
    let at = json!([0.0, 0.0]);
    let line = env.run(
        "draftbuilder.text.line",
        json!({"lines": ["old"], "position": at}),
    );
    let rich = env.run(
        "draftbuilder.text.paragraph",
        json!({"lines": ["old"], "position": at}),
    );
    let id = |created: &Value| created["ids"][0].as_str().unwrap().to_owned();
    type_lines(&env, &["TEXTEDIT", &id(&line), "new"]);
    type_lines(&env, &["TEXTEDIT", &id(&rich), "one", "two", ""]);
    assert_eq!(text_at(&values(&env, TEXT)[0], field::CONTENT), Some("new"));
    assert_eq!(paragraphs(&values(&env, RICH_TEXT)[0]), ["one", "two"]);
}

#[test]
fn text_survives_a_save_to_dxf_and_an_open() {
    let mut env = drawing("millimeter");
    env.run(
        "draftbuilder.text.style",
        json!({"name": "Notes", "width_factor": 0.8}),
    );
    env.run(
        "draftbuilder.text.line",
        json!({"lines": ["Ölçü 1"], "position": [1.0, 2.0], "height": 3.0, "style": "Notes",
               "halign": "right", "valign": "top"}),
    );
    env.run(
        "draftbuilder.text.paragraph",
        json!({"lines": ["a {b}", "c\\d"], "position": [5.0, 6.0], "width": 40.0, "height": 2.0,
               "attachment": "middle_center"}),
    );
    let path = env.path("text.dxf");
    env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let mut read = Env::new();
    let path = read.write("text.dxf", &bytes);
    read.run("draftbuilder.drawing.open_dxf", json!({"path": path}));

    let line = &values(&read, TEXT)[0];
    assert_eq!(text_at(line, field::CONTENT), Some("Ölçü 1"));
    near(position(line), [1.0, 2.0]);
    assert_eq!(f64_at(line, field::HEIGHT), Some(3.0));
    assert_eq!(line[field::HALIGN], Some(Stored::Enum(2)));
    assert_eq!(line[field::VALIGN], Some(Stored::Enum(3)));
    let Some(Stored::Reference(style)) = line[field::STYLE] else {
        panic!("no style");
    };
    let name = common::name_of(&read.document.snapshot(), style);
    assert_eq!(name.as_deref(), Some("Notes"));
    let rich = &values(&read, RICH_TEXT)[0];
    assert_eq!(paragraphs(rich), ["a {b}", "c\\d"]);
    near(position(rich), [5.0, 6.0]);
    assert_eq!(f64_at(rich, field::WIDTH), Some(40.0));
    assert_eq!(rich[field::ATTACHMENT], Some(Stored::Enum(4)));
}

#[test]
fn refused_values_change_nothing() {
    let mut env = drawing("millimeter");
    let text = env.run(
        "draftbuilder.text.line",
        json!({"lines": ["a"], "position": [0.0, 0.0]}),
    );
    let before = state(&env.document.snapshot());
    let line = "draftbuilder.text.line";
    let style = "draftbuilder.text.style";
    for (command, params, code) in [
        (
            line,
            json!({"lines": ["a"], "position": [0.0, 0.0], "style": "none"}),
            "db.cmd.text_style_unknown",
        ),
        (
            line,
            json!({"lines": ["a"], "position": [0.0, 0.0], "height": 0.0}),
            "db.cmd.value_invalid",
        ),
        (
            "draftbuilder.text.paragraph",
            json!({"lines": ["a"], "position": [0.0, 0.0], "width": -1.0}),
            "db.cmd.value_invalid",
        ),
        (
            "draftbuilder.text.edit",
            json!({"object": text["ids"][0], "lines": ["a", "b"]}),
            "db.cmd.value_invalid",
        ),
        (style, json!({"name": "a|b"}), "db.cmd.name_invalid"),
        (
            style,
            json!({"name": "a", "width_factor": 0.0}),
            "db.cmd.value_invalid",
        ),
        (
            style,
            json!({"name": "a", "oblique": 1.5}),
            "db.cmd.value_invalid",
        ),
    ] {
        let error = env.invoke(command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
    }
    assert_eq!(state(&env.document.snapshot()), before);
}

#[test]
fn find_replaces_in_every_kind_of_text_in_one_step() {
    let mut env = drawing("millimeter");
    let at = json!([0.0, 0.0]);
    env.run(
        "draftbuilder.text.line",
        json!({"lines": ["Room 1, ROOM 12"], "position": at}),
    );
    env.run(
        "draftbuilder.text.paragraph",
        json!({"lines": ["the room", "roomy"], "position": at}),
    );
    env.run(
        "draftbuilder.dimension.linear",
        json!({"measured": {"mode": "points", "first": [0.0, 0.0], "second": [30.0, 0.0]},
               "line": [15.0, -10.0], "text": "<> room"}),
    );
    let before = state(&env.document.snapshot());
    let found = env.run("draftbuilder.text.find", json!({"find": "room"}));
    assert_eq!(found["found"], 5);
    assert_eq!(found["replaced"], 0);
    assert_eq!(found["objects"].as_array().unwrap().len(), 3);
    assert_eq!(state(&env.document.snapshot()), before);

    let found = env.run(
        "draftbuilder.text.find",
        json!({"find": "room", "replace": "Oda", "whole_words": true}),
    );
    assert_eq!(
        (&found["found"], &found["replaced"]),
        (&json!(4), &json!(4))
    );
    let line = |env: &Env| {
        text_at(&values(env, TEXT)[0], field::CONTENT)
            .unwrap()
            .to_owned()
    };
    assert_eq!(line(&env), "Oda 1, Oda 12");
    assert_eq!(
        paragraphs(&values(&env, RICH_TEXT)[0]),
        ["the Oda", "roomy"]
    );
    let dimension = &values(&env, arc_draft::dimension::DIMENSION)[0];
    assert_eq!(
        text_at(dimension, arc_draft::dimension::field::TEXT_OVERRIDE),
        Some("{} Oda")
    );
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(state(&env.document.snapshot()), before);

    // Capital letters count when asked, and a text is never left empty.
    let found = env.run(
        "draftbuilder.text.find",
        json!({"find": "Room 1, ROOM 12", "replace": "", "match_case": true}),
    );
    assert_eq!(
        (&found["found"], &found["replaced"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(found["kept"].as_array().unwrap().len(), 1);
    type_lines(&env, &["FIND", "ROOM 12", "Straße"]);
    assert_eq!(line(&env), "Room 1, Straße");
    let found = env.run("draftbuilder.text.find", json!({"find": "STRASSE"}));
    assert_eq!(found["found"], 1);
}
