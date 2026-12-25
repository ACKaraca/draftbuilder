//! What the window draws of a drawing with a layout: the current space only, and a layout with its
//! paper and its viewports.

#![allow(clippy::unwrap_used, reason = "test code")]

use std::sync::Arc;

use arc_base::ObjectId;
use arc_command::{Invocation, Invoker, Permission, Session, Surface};
use arc_doc::graph::Evaluators;
use arc_doc::{Document, DocumentConfig, Snapshot};
use arc_draft::layout::{LAYOUT, VIEWPORT};
use arc_draft::text::TEXT;
use arc_draft::types::LINE;
use draftbuilder_ui::sheet::Drawing;
use serde_json::{Value, json};

/// The numbers of render items of the lines, the paper and the viewports of the drawing.
fn drawn(drawing: &Drawing, snapshot: &Snapshot) -> [Vec<usize>; 3] {
    [LINE, LAYOUT, VIEWPORT].map(|key| {
        let mut objects: Vec<_> = snapshot.iter_type(key).unwrap().collect();
        objects.sort_by_key(|(_, object)| object.id);
        let items = |object| drawing.extract(snapshot, object).unwrap().items.len();
        objects.iter().map(|(_, object)| items(object)).collect()
    })
}

#[test]
fn the_window_draws_the_current_space_and_a_layout_as_a_sheet() {
    let empty = Snapshot::empty(Arc::new(draftbuilder_commands::types().unwrap()));
    let config = DocumentConfig::default();
    let document = Document::open(empty, Arc::new(Evaluators::new()), config).unwrap();
    draftbuilder_commands::install(&document);
    let commands = draftbuilder_commands::registry().unwrap();
    let session = Session::new(
        Surface::Automation,
        [Permission::Edit, Permission::Read, Permission::FileRead],
    );
    let mut seed = 0;
    let mut run = |command: &str, params: Value| {
        seed += 1;
        let invocation = Invocation {
            seed,
            ..Invocation::new(command, params)
        };
        let ran = Invoker::new(&commands).invoke(&document, &session, invocation);
        ran.unwrap().value
    };
    run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    let line = |y: f64| json!({"points": [[0.0, y], [100.0, y]]});
    let first = run("draftbuilder.draw.line", line(5.0));
    run(
        "draftbuilder.layout.edit",
        json!({"operation": {"action": "new", "name": "A"}}),
    );
    run("draftbuilder.viewport.create", json!({"layout": "A"}));
    let drawing = Drawing::default();
    assert_eq!(
        drawn(&drawing, &document.snapshot()),
        [vec![1], vec![0], vec![0]],
        "the model space"
    );

    run(
        "draftbuilder.layout.edit",
        json!({"operation": {"action": "set", "name": "A"}}),
    );
    let second = run("draftbuilder.draw.line", line(20.0));
    let id = |made: &Value| made["ids"][0].as_str().unwrap().parse::<ObjectId>();
    let mut lines = [(id(&first).unwrap(), 0), (id(&second).unwrap(), 1)];
    lines.sort_unstable();
    // The paper is its edge and its margins; the viewport is its frame and the line in the model space.
    assert_eq!(
        drawn(&drawing, &document.snapshot()),
        [lines.map(|(_, items)| items).to_vec(), vec![2], vec![2]],
        "the sheet"
    );

    // Only what has the current annotation scale is drawn, and undo of the scale draws it again.
    let set = |name: &str, value: Value| json!({"name": name, "value": value});
    let model = json!({"operation": {"action": "set", "name": "Model"}});
    run("draftbuilder.layout.edit", model);
    run(
        "draftbuilder.settings.set",
        set("annotation.new_objects", json!(true)),
    );
    let text = json!({"lines": ["Wall"], "position": [0.0, 0.0], "height": 2.5});
    run("draftbuilder.text.line", text);
    let shown = || {
        let snapshot = document.snapshot();
        let (_, text) = snapshot.iter_type(TEXT).unwrap().next().unwrap();
        !drawing.extract(&snapshot, text).unwrap().items.is_empty()
    };
    assert!(shown());
    run(
        "draftbuilder.settings.set",
        set("annotation.scale.current", json!(50.0)),
    );
    assert!(!shown());
    assert!(document.undo().wait().unwrap().value);
    assert!(shown());
}
