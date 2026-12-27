//! PUBLISH: the pages of several drawings in one PDF file, their order, and what cannot be printed.

#![allow(clippy::unwrap_used, reason = "test code")]

mod common;

use common::Env;
use serde_json::{Value, json};

const PUBLISH: &str = "draftbuilder.plot.publish";

/// Writes a drawing with a line and the layouts `layouts`, each with a line of its own, and an empty one.
fn write(env: &Env, name: &str, layouts: &[&str]) {
    let mut other = Env::new();
    other.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    let line = json!({"points": [[0.0, 0.0], [50.0, 20.0]]});
    other.run("draftbuilder.draw.line", line.clone());
    for layout in layouts {
        other.run(
            "draftbuilder.layout.edit",
            json!({"operation": {"action": "new", "name": layout}}),
        );
        other.run(
            "draftbuilder.layout.edit",
            json!({"operation": {"action": "set", "name": layout}}),
        );
        if *layout != "Empty" {
            other.run("draftbuilder.draw.line", line.clone());
        }
    }
    let path = other.path(name);
    other.run("draftbuilder.drawing.save_dxf", json!({"path": path}));
    std::fs::copy(path, env.path(name)).unwrap();
}

/// The drawing and the layout of each page.
fn pages(env: &Env, result: &Value) -> Vec<String> {
    let sheets = result["sheets"].as_array().unwrap();
    sheets
        .iter()
        .map(|sheet| {
            let drawing = sheet["drawing"].as_str().unwrap();
            let name = std::path::Path::new(drawing)
                .strip_prefix(&env.dir)
                .unwrap();
            let layout = sheet["layout"].as_str().unwrap_or("model");
            format!("{} {layout}", name.display())
        })
        .collect()
}

#[test]
fn a_folder_is_one_file_with_a_page_for_each_sheet() {
    let mut env = Env::new();
    write(&env, "p10.dxf", &["Plan", "Empty", "Section"]);
    write(&env, "p2.dxf", &["Empty"]);
    // The file that p2.dxf was saved from, a broken one, and something else.
    std::fs::write(env.path("p2.dwg"), b"AC1032").unwrap();
    std::fs::write(env.path("p3.dwg"), b"AC1032").unwrap();
    std::fs::write(env.path("notes.txt"), b"x").unwrap();
    let out = env.path("all.pdf");
    let folder = env.dir.to_string_lossy().into_owned();
    let result = env.run(
        PUBLISH,
        json!({"path": out, "sheets": [{"drawing": folder}]}),
    );
    assert_eq!(
        pages(&env, &result),
        ["p2.dxf model", "p10.dxf Plan", "p10.dxf Section"]
    );
    let failed = result["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0]["drawing"].as_str().unwrap().ends_with("p3.dwg"));
    let bytes = std::fs::read(out).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("/Count 3"));

    // Chosen layouts in the order given; an unknown one does not stop the rest.
    let result = env.run(
        PUBLISH,
        json!({"path": env.path("some.pdf"), "sheets": [
            {"drawing": env.path("p10.dxf"), "layouts": ["Section", "None", "plan"]},
        ]}),
    );
    assert_eq!(pages(&env, &result), ["p10.dxf Section", "p10.dxf plan"]);
    assert_eq!(result["failed"][0]["code"], "db.cmd.layout_unknown");
}

#[test]
fn a_file_without_a_page_is_not_written() {
    let mut env = Env::new();
    let folder = env.dir.to_string_lossy().into_owned();
    for (sheets, path, code) in [
        (
            json!([{"drawing": folder}]),
            "a.pdf",
            "db.cmd.publish_empty",
        ),
        (
            json!([{"drawing": env.path("none.dxf")}]),
            "a.pdf",
            "cmd.path.not_found",
        ),
        (
            json!([{"drawing": folder}]),
            "a.svg",
            "db.cmd.plot_format_unknown",
        ),
        (
            json!([{"drawing": std::env::temp_dir()}]),
            "a.pdf",
            "cmd.path.outside_roots",
        ),
    ] {
        let params = json!({"path": env.path(path), "sheets": sheets});
        let error = env.invoke(PUBLISH, params).unwrap_err();
        assert_eq!(error.code(), code);
        assert!(!env.dir.join(path).exists());
    }
}
