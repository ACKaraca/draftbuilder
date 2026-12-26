//! Tables: making them, what is typed into their cells, formulas, rows, columns and merged cells, styles,
//! the typed forms, undo and redo, and the round trip through DXF.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeMap;

use arc_command::{CommandLine, Submitted, Target};
use arc_doc::Value;
use arc_draft::style::TABLE_STYLE;
use arc_draft::table::{Content, Merge, TABLE, Table, resolve};
use common::Env;
use serde_json::{Value as Json, json};

const KEYS: [&str; 2] = [TABLE, TABLE_STYLE];
const CREATE: &str = "draftbuilder.table.create";
const EDIT: &str = "draftbuilder.table.edit";
const MODIFY: &str = "draftbuilder.table.modify";
const STYLE: &str = "draftbuilder.table.style";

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

/// The only table.
fn table(env: &Env) -> Table {
    let snapshot = env.document.snapshot();
    let mut all = snapshot.iter_type(TABLE).unwrap();
    let table = Table::from_values(&all.next().unwrap().1.values);
    assert!(all.next().is_none());
    table
}

/// What the cell shows.
fn shown(env: &Env, row: usize, column: usize) -> String {
    let snapshot = env.document.snapshot();
    let id = snapshot.iter_type(TABLE).unwrap().next().unwrap().1.id;
    let resolved = resolve(
        &snapshot,
        id,
        &arc_draft::display::DisplayOptions::default(),
    )
    .unwrap();
    resolved
        .texts
        .get(&(row, column))
        .cloned()
        .unwrap_or_default()
}

/// A table of two columns with a title, a header and two data rows whose sum is in the last one.
fn made() -> (Env, String) {
    let mut env = drawing();
    let style = json!({"name": "List", "margin": 0.5, "data": {"text_height": 3.0, "align": "right",
        "decimals": 1}});
    replay(&mut env, STYLE, style);
    let params = json!({"position": [10.0, 100.0], "columns": 2, "rows": 3, "style": "list",
        "cells": [["Doors"], ["Kind", "Count"], ["Steel", "2"], ["Wood", "3.5"], ["", "=SUM(B3:B4)"]]});
    let id = replay(&mut env, CREATE, params)["ids"][0].clone();
    (env, id.as_str().unwrap().to_owned())
}

#[test]
fn a_table_adds_up_and_survives_dxf() {
    let (mut env, id) = made();
    let made = table(&env);
    assert_eq!((made.rows.len(), made.widths.len()), (5, 2));
    // A data row holds a line of text of the style with the margins: 3 * 5/3 + 2 * 0.5.
    assert!((made.rows[2].height - 6.0).abs() < 1e-9 && (made.widths[0] - 60.0).abs() < 1e-9);
    assert_eq!(shown(&env, 4, 1), "5.5");
    let cells = json!([{"cell": "B3", "text": "4"}, {"cell": "A5", "text": "'=all"}]);
    replay(&mut env, EDIT, json!({"object": id, "cells": cells}));
    assert_eq!([shown(&env, 4, 1), shown(&env, 4, 0)], ["7.5", "=all"]);

    let read = reopened(&mut env);
    let (a, b) = (table(&env), table(&read));
    assert_eq!(
        (&a.widths, &a.merges, a.position),
        (&b.widths, &b.merges, b.position)
    );
    assert_eq!(shown(&read, 0, 0), "Doors");
    assert_eq!(shown(&read, 4, 1), "7.5");
}

#[test]
fn rows_columns_and_merged_cells_change() {
    let (mut env, id) = made();
    let mut change = |action: &str, cell: &str, more: Json| {
        let mut params = json!({"object": id, "action": action, "cell": cell});
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        replay(&mut env, MODIFY, params);
        table(&env)
    };
    let t = change("row_below", "A3", json!({}));
    assert_eq!(t.rows.len(), 6);
    // The new row is inside the range, so it counts too.
    assert_eq!(
        t.cell(5, 1).unwrap().content,
        Content::Formula("sum([B3, B4, B5])".to_owned())
    );
    let t = change("column_right", "B3", json!({}));
    assert_eq!(t.widths.len(), 3);
    let t = change("merge", "A4", json!({"to": "B5"}));
    let merge = Merge {
        row: 3,
        column: 0,
        rows: 2,
        columns: 2,
    };
    assert!(t.merges.contains(&merge));
    // The rows are counted from the edge of the merged range.
    let t = change("row_below", "B5", json!({}));
    assert_eq!(t.rows.len(), 7);
    assert!(t.merges.contains(&merge));
    let t = change("unmerge", "B5", json!({}));
    assert!(!t.merges.contains(&merge));
    let t = change("row_height", "A3", json!({"size": 9.0}));
    assert_eq!(t.rows[2].height, 9.0);
    let t = change("column_width", "C3", json!({"size": 12.0}));
    assert_eq!(t.widths[2], 12.0);
    assert_eq!(change("delete_column", "C3", json!({})).widths.len(), 2);
    assert_eq!(change("delete_row", "A3", json!({})).rows.len(), 6);
}

#[test]
fn tables_are_typed() {
    let env = drawing();
    type_lines(&env, &["TABLESTYLE", "List", "5", "4", "3", "1"]);
    type_lines(&env, &["TB", "3", "2", "0,0"]);
    let id = state(&env)[0].0.clone();
    // The title, by a point in its second column, and a data cell by name.
    let lines = ["TABLEDIT", &id, "70,-2", "Rooms", "name", "b3", "12", ""];
    type_lines(&env, &lines);
    assert_eq!(shown(&env, 0, 0), "Rooms");
    assert_eq!(
        table(&env).cell(2, 1).unwrap().content,
        Content::Number(12.0)
    );
    type_lines(&env, &["TM", &id, "row_above", "name", "A3"]);
    type_lines(
        &env,
        &["TABLEMODIFY", &id, "merge", "name", "A3", "name", "B3"],
    );
    type_lines(&env, &["TM", &id, "column_width", "name", "C3", "25"]);
    let t = table(&env);
    assert_eq!((t.rows.len(), t.merges.len(), t.widths[2]), (5, 2, 25.0));
}

#[test]
fn texts_in_cells_are_found_and_numbers_are_not() {
    let (mut env, _) = made();
    let params = json!({"find": "Wood", "replace": "Oak"});
    let found = replay(&mut env, "draftbuilder.text.find", params);
    assert_eq!(found["replaced"], 1);
    assert_eq!(shown(&env, 3, 0), "Oak");
    let found = env.run("draftbuilder.text.find", json!({"find": "3.5"}));
    assert_eq!(found["found"], 0);
}

#[test]
fn wrong_cells_and_sizes_are_refused() {
    let (mut env, id) = made();
    let base = json!({"position": [0.0, 0.0], "columns": 2, "rows": 1});
    for (field, value, code) in [
        ("columns", json!(0), "cmd.params.invalid"),
        ("rows", json!(5000), "cmd.params.invalid"),
        ("column_width", json!(-1.0), "db.cmd.value_invalid"),
        ("cells", json!([["a", "b"]]), "db.cmd.value_invalid"),
        (
            "cells",
            json!([["a"], ["b", "c", "d"]]),
            "db.cmd.value_invalid",
        ),
    ] {
        let mut params = base.clone();
        params[field] = value;
        assert_eq!(fail(&mut env, CREATE, params), code, "{field}");
    }
    let cells = json!([{"cell": "Z9", "text": "x"}]);
    let params = json!({"object": id, "cells": cells});
    assert_eq!(fail(&mut env, EDIT, params), "db.cmd.value_invalid");
    let params = json!({"object": id, "action": "row_height", "cell": "A3"});
    assert_eq!(fail(&mut env, MODIFY, params), "db.cmd.value_invalid");
    // The sum needs only the cells that are left, a product needs both.
    let cells = json!([{"cell": "A5", "text": "=B3*B4"}]);
    env.run(EDIT, json!({"object": id, "cells": cells}));
    let params = json!({"object": id, "action": "delete_row", "cell": "A3"});
    assert_eq!(
        fail(&mut env, MODIFY, params),
        "draft.table.formula_invalid"
    );
    let params = json!({"object": id, "action": "unmerge", "cell": "A3"});
    assert_eq!(fail(&mut env, MODIFY, params), "db.cmd.nothing_to_change");
    let style = json!({"name": "List", "data": {"decimals": 9}});
    assert_eq!(fail(&mut env, STYLE, style), "cmd.params.invalid");
}
