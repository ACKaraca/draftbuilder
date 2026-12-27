//! DWGOUT: a DWG copy of the drawing, which is always a new file.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use common::Env;
use serde_json::json;

const EXPORT: &str = "draftbuilder.drawing.export_dwg";

fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    let points = json!({"points": [[0.0, 0.0], [100.0, 0.0]]});
    env.run("draftbuilder.draw.line", points);
    let shape = json!({"mode": "center", "center": [5.0, 5.0], "radius": 2.5});
    env.run("draftbuilder.draw.circle", json!({"shape": shape}));
    env
}

#[test]
fn a_copy_opens_again_with_the_same_objects_and_leaves_the_drawing_alone() {
    for version in ["2000", "2018"] {
        let mut env = drawing();
        let path = env.path("copy.dwg");
        let revision = env.document.snapshot().revision();
        let result = env.run(EXPORT, json!({"path": path, "version": version}));
        assert_eq!(result["missing"], json!([]), "{result}");
        assert_eq!(result["changed"], json!([]), "{result}");
        assert_eq!(result["entities"], 2);
        assert_eq!(env.document.snapshot().revision(), revision);
        let against = env.run("draftbuilder.drawing.compare", json!({"path": path}));
        assert_eq!(against["same"], 2, "{against}");
        assert_eq!(against["modified"], 0, "{against}");
    }
}

#[test]
fn an_existing_file_and_another_name_are_refused() {
    let mut env = drawing();
    let path = env.path("copy.dwg");
    std::fs::write(&path, b"mine").unwrap();
    let code = |env: &mut Env, path: &str| env.invoke(EXPORT, json!({"path": path})).unwrap_err();
    assert_eq!(code(&mut env, &path).code(), "db.cmd.target_exists");
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    let other = env.path("copy.dxf");
    assert_eq!(code(&mut env, &other).code(), "db.cmd.name_not_dwg");
}

#[test]
fn annotations_of_our_own_are_in_the_copy_of_every_version() {
    let mut env = drawing();
    let mut run = |command: &str, params| env.run(&format!("draftbuilder.{command}"), params);
    let arc = json!({"method": "start_center_end", "start": [10.0, 0.0], "center": [0.0, 0.0], "end": [0.0, 10.0]});
    let arc = run("draw.arc", json!({"shape": arc}))["ids"][0].clone();
    run(
        "dimension.arc_length",
        json!({"object": arc, "line": [12.0, 12.0]}),
    );
    let points = json!({"points": [[0.0, 0.0], [1.0, 2.0], [2.0, 0.0], [3.0, 2.0]]});
    let spline = run("draw.spline", points)["ids"][0].clone();
    let grid = json!({"objects": [spline], "rows": 2, "columns": 3, "row_spacing": 30.0, "column_spacing": 20.0});
    run("modify.array_rect", grid);
    let cells = json!([
        ["Doors"],
        ["Kind", "Count"],
        ["Çelik", "2"],
        ["Wood", "3.5"],
        ["", "=SUM(B3:B4)"]
    ]);
    let table = json!({"position": [10.0, 100.0], "columns": 2, "rows": 3, "cells": cells});
    run("table.create", table);
    let leader =
        json!({"leaders": [[[0.0, 0.0]]], "landing": [20.0, 30.0], "lines": ["Steel", "S235"]});
    run("leader.create", leader);
    for version in ["2000", "2004", "2007", "2010", "2013", "2018"] {
        let path = env.path(&format!("{version}.dwg"));
        let result = env.run(EXPORT, json!({"path": path, "version": version}));
        assert_eq!(result["missing"], json!([]), "{result}");
        assert_eq!(result["changed"], json!([]), "{result}");
        assert_eq!(result["curves_without_fit_points"], 1);
    }
}
