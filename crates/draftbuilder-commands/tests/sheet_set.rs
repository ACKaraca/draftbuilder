//! Sheet sets: making one from a folder, changing its sheets, publishing it, and the list in a drawing.

#![allow(clippy::unwrap_used, reason = "test code")]

mod common;

use common::Env;
use serde_json::{Value, json};

const CREATE: &str = "draftbuilder.sheet_set.create";
const OPEN: &str = "draftbuilder.sheet_set.open";
const EDIT: &str = "draftbuilder.sheet_set.edit";
const LIST: &str = "draftbuilder.sheet_set.table";

/// Writes a drawing with a line in the model space and in each of `layouts`.
fn write(env: &Env, name: &str, layouts: &[&str]) {
    let mut other = Env::new();
    other.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    let line = json!({"points": [[0.0, 0.0], [50.0, 20.0]]});
    other.run("draftbuilder.draw.line", line.clone());
    for layout in layouts {
        for action in ["new", "set"] {
            other.run(
                "draftbuilder.layout.edit",
                json!({"operation": {"action": action, "name": layout}}),
            );
        }
        other.run("draftbuilder.draw.line", line.clone());
    }
    let path = other.path("drawing.dxf");
    other.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    std::fs::copy(path, env.path(name)).unwrap();
}

/// The number, the title and the drawing of each sheet.
fn sheets(result: &Value) -> Vec<String> {
    let sheets = result["set"]["sheets"].as_array().unwrap();
    let field = |sheet: &Value, name: &str| sheet[name].as_str().unwrap().to_owned();
    sheets
        .iter()
        .map(|s| {
            ["number", "title", "drawing"]
                .map(|n| field(s, n))
                .join("|")
        })
        .collect()
}

#[test]
fn a_set_is_made_changed_published_and_listed() {
    let mut env = Env::new();
    std::fs::create_dir(env.path("plans")).unwrap();
    write(&env, "plans/p10.dxf", &["Plan", "Section"]);
    write(&env, "plans/p2.dxf", &[]);
    std::fs::write(env.path("plans/p3.dwg"), b"AC1032").unwrap();
    let path = env.path("project.arcsheets");
    let made = env.run(
        CREATE,
        json!({"path": path, "sheets": [{"drawing": env.path("plans")}]}),
    );
    assert_eq!(
        sheets(&made),
        [
            "1|p2|plans/p2.dxf",
            "2|p10 - Plan|plans/p10.dxf",
            "3|p10 - Section|plans/p10.dxf"
        ]
    );
    assert_eq!(made["set"]["name"], "project");
    assert_eq!(made["failed"].as_array().unwrap().len(), 1);

    let mut edit = |operation: Value| {
        env.run(EDIT, json!({"path": path, "operation": operation}));
    };
    edit(
        json!({"action": "change", "ids": [2, 3], "subset": "Plans/Ground",
        "properties": {"Issue": "1", "None": ""}}),
    );
    edit(json!({"action": "change", "ids": [3], "title": "Section A"}));
    edit(json!({"action": "move", "ids": [3], "before": 1}));
    edit(json!({"action": "number", "prefix": "A-", "digits": 2}));
    edit(json!({"action": "set", "name": "House"}));
    std::fs::remove_file(env.path("plans/p2.dxf")).unwrap();
    let opened = env.run(OPEN, json!({"path": path}));
    assert_eq!(
        sheets(&opened),
        [
            "A-01|Section A|plans/p10.dxf",
            "A-02|p2|plans/p2.dxf",
            "A-03|p10 - Plan|plans/p10.dxf"
        ]
    );
    assert_eq!(opened["missing"], json!([1]));
    let first = &opened["set"]["sheets"][0];
    assert_eq!(first["properties"], json!({"Issue": "1"}));

    // The sheets of a set are its pages, in its order and by their names.
    let mut publish = |name: &str, sheets: Value| {
        let out = env.path(name);
        let result = env.run(
            "draftbuilder.plot.publish",
            json!({"path": out, "sheets": [sheets]}),
        );
        let pages = result["sheets"].as_array().unwrap().iter();
        let pages: Vec<_> = pages.map(|p| p["layout"].clone()).collect();
        let failed = result["failed"].as_array().unwrap().len();
        let bytes = std::fs::read(out).unwrap();
        (
            pages,
            failed,
            String::from_utf8_lossy(&bytes).contains("A-01 Section A"),
        )
    };
    let all = publish("all.pdf", json!({"drawing": path}));
    assert_eq!(all, (vec![json!("Section"), json!("Plan")], 1, true));
    let some = publish("some.pdf", json!({"drawing": path, "subset": "Plans"}));
    assert_eq!(some, (vec![json!("Section"), json!("Plan")], 0, true));

    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env.run(
        LIST,
        json!({"path": path, "position": [0.0, 0.0], "header": ["No", "Title"]}),
    );
    env.run(
        "draftbuilder.drawing.save_dxf",
        json!({"path": env.path("list.dxf")}),
    );
    let list = std::fs::read_to_string(env.path("list.dxf")).unwrap();
    for text in ["House", "Title", "A-03", "Section A"] {
        assert!(list.contains(text), "{text}");
    }
}

#[test]
fn a_refused_change_leaves_the_file_as_it_is() {
    let mut env = Env::new();
    let path = env.path("a.arcsheets");
    env.run(CREATE, json!({"path": path}));
    let before = std::fs::read(&path).unwrap();
    let remove = json!({"path": path, "operation": {"action": "remove", "ids": [7]}});
    let list = json!({"path": path, "position": [0.0, 0.0]});
    for (command, params, code) in [
        (EDIT, remove, "db.cmd.sheet_unknown"),
        (LIST, list, "db.cmd.sheet_set_empty"),
        (
            CREATE,
            json!({"path": env.path("a.txt")}),
            "db.cmd.sheet_set_invalid",
        ),
        (
            CREATE,
            json!({"path": std::env::temp_dir().join("outside.arcsheets")}),
            "cmd.path.outside_roots",
        ),
    ] {
        assert_eq!(env.invoke(command, params).unwrap_err().code(), code);
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
