//! Plot style tables: the pens of a plot of the model space and of a layout, changing a table, undo and
//! redo of the exact content, the typed forms, what a plot and a save report, and what is refused.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_command::{CommandLine, Submitted, Target};
use arc_draft::layout::LAYOUT;
use arc_draft::plot_style::{PLOT_STYLE_TABLE, PlotStyleTable};
use common::Env;
use serde_json::{Value, json};

const STYLE: &str = "draftbuilder.plot.style";
const PLOT: &str = "draftbuilder.plot.file";
const SETUP: &str = "draftbuilder.layout.page_setup";

/// A drawing in millimeters with a line of 100 mm in each of the colors 1 and 3, and a layout with a
/// viewport that shows both.
fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    for (color, y) in [(1, 0.0), (3, 50.0)] {
        let line = json!({"points": [[0.0, y], [100.0, y]]});
        let made = env.run("draftbuilder.draw.line", line);
        let change = json!({"objects": made["ids"], "color": color});
        env.run("draftbuilder.property.change", change);
    }
    let operation = json!({"action": "new", "name": "A"});
    env.run("draftbuilder.layout.edit", json!({"operation": operation}));
    env.run("draftbuilder.viewport.create", json!({"layout": "A"}));
    env
}

/// The color and the width of each stroke of an SVG plot, sorted, and the product's codes in its report.
fn pens(env: &mut Env, mut params: Value) -> (Vec<(String, String)>, Vec<String>) {
    let path = env.path("pens.svg");
    params["path"] = json!(path);
    let result = env.run(PLOT, params);
    let svg = std::fs::read_to_string(path).unwrap();
    let value = |tag: &str, name: &str| {
        let rest = tag.split(&format!(" {name}=\"")).nth(1)?;
        Some(rest.split('"').next()?.to_owned())
    };
    let mut pens: Vec<_> = svg
        .split('<')
        .filter_map(|tag| Some((value(tag, "stroke")?, value(tag, "stroke-width")?)))
        .collect();
    pens.sort();
    let items = result["report"]["items"].as_array().unwrap();
    let codes = items
        .iter()
        .filter_map(|i| i["reason"].as_str())
        .filter(|code| code.starts_with("db.io."));
    (pens, codes.map(str::to_owned).collect())
}

/// The styles of every table and the table of every layout, as stored.
fn state(env: &Env) -> String {
    let snapshot = env.document.snapshot();
    let types = [PLOT_STYLE_TABLE, LAYOUT].into_iter();
    let objects = types.flat_map(|key| snapshot.iter_type(key).unwrap());
    let rows = objects.map(|(_, o)| (o.id, format!("{:?}", o.values)));
    format!("{:?}", rows.collect::<BTreeMap<_, _>>())
}

fn run_and_replay(env: &mut Env, command: &str, params: Value) -> Value {
    let before = state(env);
    let result = env.run(command, params);
    let after = state(env);
    assert_ne!(before, after);
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(state(env), before, "undo of {command}");
    assert!(env.document.redo().wait().unwrap().value);
    assert_eq!(state(env), after, "redo of {command}");
    result
}

#[test]
fn a_table_sets_the_pens_of_the_model_space_and_of_a_layout() {
    let mut env = drawing();
    let (own, _) = pens(&mut env, json!({}));
    let black = json!({"table": "Mono", "pen": [0, 0, 0], "lineweight": 0.35});
    let made = run_and_replay(&mut env, STYLE, black);
    assert_eq!(made["created"], json!(true));
    let styled = json!({"style_table": "mono"});
    let mono = vec![("#000000".to_owned(), "0.35".to_owned()); 2];
    assert_eq!(pens(&mut env, styled.clone()).0, mono);
    assert_eq!(pens(&mut env, json!({})).0, own, "only when it is named");

    // Another style for one color leaves the other as it was.
    let red = json!({"table": "MONO", "colors": [1], "lineweight": 0.7});
    let changed = run_and_replay(&mut env, STYLE, red);
    assert_eq!(changed["id"], made["id"]);
    let (mixed, _) = pens(&mut env, styled);
    assert_eq!(mixed[0], mono[0]);
    assert_eq!(mixed[1], ("#ff0000".to_owned(), "0.7".to_owned()));

    let (plain, _) = pens(&mut env, json!({"layout": "A"}));
    let setup = json!({"layout": "A", "style_table": "mono"});
    run_and_replay(&mut env, SETUP, setup);
    assert_eq!(pens(&mut env, json!({"layout": "A"})).0, mixed);
    let none = json!({"layout": "A", "style_table": ""});
    run_and_replay(&mut env, SETUP, none);
    assert_eq!(pens(&mut env, json!({"layout": "A"})).0, plain);
}

#[test]
fn a_file_without_the_table_is_reported_when_saved_and_when_plotted() {
    let mut env = drawing();
    env.run(STYLE, json!({"table": "Mono", "pen": [0, 0, 0]}));
    env.run(SETUP, json!({"layout": "A", "style_table": "Mono"}));
    let path = env.path("styled.dxf");
    let saved = env.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    let left_out = |report: &Value| {
        report
            .to_string()
            .contains("db.io.plot_style_table_left_out")
    };
    assert!(left_out(&saved["report"]), "{saved}");
    assert_eq!(pens(&mut env, json!({"layout": "A"})).1, [""; 0]);

    let mut opened = Env::new();
    let path = opened.write("styled.dxf", &std::fs::read(&path).unwrap());
    opened.run("draftbuilder.drawing.open_dxf", json!({"path": path}));
    let (_, codes) = pens(&mut opened, json!({"layout": "A"}));
    assert_eq!(codes, ["db.io.plot_style_table_missing"]);
    // Made again under the name the layout kept, the table applies.
    opened.run(STYLE, json!({"table": "Mono", "pen": [0, 0, 0]}));
    let (styled, codes) = pens(&mut opened, json!({"layout": "A"}));
    assert!(codes.is_empty() && styled.iter().all(|(color, _)| color == "#000000"));
}

#[test]
fn the_typed_forms_make_a_table_and_use_it() {
    let mut env = drawing();
    let path = env.path("typed.svg");
    let submit = |env: &Env, lines: &[&str]| {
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
    };
    submit(&env, &["PLOTSTYLE", "Mono", "1, 3-5", "Black", "0.5", "50"]);
    let snapshot = env.document.snapshot();
    let (_, table) = snapshot
        .iter_type(PLOT_STYLE_TABLE)
        .unwrap()
        .next()
        .unwrap();
    let table = PlotStyleTable::from_values(&table.values);
    let indices: Vec<_> = table.entries.iter().filter_map(|e| e.index).collect();
    assert_eq!(indices, [1, 3, 4, 5]);
    assert!(table.entries.iter().all(|e| e.style.screening == 50.0));

    let keep = "keep";
    let setup = ["PAGESETUP", "A", keep, keep, keep, keep, keep, "Mono"];
    submit(&env, &setup);
    let (styled, _) = pens(&mut env, json!({"layout": "A"}));
    assert!(styled.iter().all(|(_, width)| width == "0.5"), "{styled:?}");
    let plot = ["PLOT", "all", "A4", "Landscape", "fit", "Mono", &path];
    submit(&env, &plot);
    assert!(std::fs::read_to_string(&path).unwrap().contains("0.5"));
}

#[test]
fn what_the_commands_refuse_changes_nothing() {
    let mut env = drawing();
    let named = json!({"name": "Named", "kind": "named", "styles": [{"name": "Thin"}]});
    env.run("core.draft.plot_style_table.create", named);
    let before = env.document.snapshot().revision();
    let path = env.path("refused.svg");
    let invalid = "db.cmd.value_invalid";
    let unknown = "db.cmd.plot_style_table_unknown";
    let refused = [
        (STYLE, json!({"table": "a/b"}), "db.cmd.name_invalid"),
        (STYLE, json!({"table": "Named"}), invalid),
        (
            STYLE,
            json!({"table": "M", "colors": [0]}),
            "cmd.params.invalid",
        ),
        (STYLE, json!({"table": "M", "pen": 0}), invalid),
        (STYLE, json!({"table": "M", "lineweight": -0.1}), invalid),
        (STYLE, json!({"table": "M", "screening": 101.0}), invalid),
        (SETUP, json!({"layout": "A", "style_table": "M"}), unknown),
        (PLOT, json!({"path": path, "style_table": "M"}), unknown),
        (
            PLOT,
            json!({"path": path, "layout": "A", "style_table": "Named"}),
            invalid,
        ),
    ];
    for (command, params, code) in refused {
        let error = env.invoke(command, params.clone()).unwrap_err();
        assert_eq!(error.code(), code, "{command} {params}");
    }
    assert_eq!(env.document.snapshot().revision(), before);
    assert!(!std::path::Path::new(&path).exists());
}
