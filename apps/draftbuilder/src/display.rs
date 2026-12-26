//! What the viewport draws again after a change, besides the changed objects themselves.

use std::collections::BTreeSet;

use arc_base::{Error, ObjectId, Result};
use arc_doc::events::Changes;
use arc_doc::{ReferenceField, Snapshot};
use arc_draft::types::SPACE;
use arc_gpu::Extraction;
use arc_gpu::draft::{DraftOptions, space_extractions_with_links};
use draftbuilder_commands::error::codes;

/// The drawn objects of the model space, one extraction each, for a view asked for by a program.
pub(crate) fn model_space(snapshot: &Snapshot) -> Result<Vec<(ObjectId, Extraction)>> {
    let space = draftbuilder_commands::model_space(snapshot)
        .ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let links = draftbuilder_commands::links::of(snapshot);
    let options = DraftOptions {
        images: draftbuilder_commands::image::of(snapshot),
        ..DraftOptions::default()
    };
    let drawn = space_extractions_with_links(snapshot, links.as_ref(), space, &options)?;
    Ok(drawn
        .into_iter()
        .map(|(id, d)| (id, d.extraction))
        .collect())
}

/// The objects whose drawing derives from what `changes` changed: every object that refers to a
/// changed one, over any number of steps (a dimension to its line, an entity to its layer, a layer to
/// its linetype), and the references to a block definition whose entities changed. A changed or deleted
/// space may be another current space, so everything is drawn again.
#[must_use]
pub(crate) fn dependents(snapshot: &Snapshot, changes: &Changes) -> Vec<ObjectId> {
    let Changes::Listed(by_type) = changes else {
        return Vec::new();
    };
    let another_space = by_type.iter().any(|(key, groups)| {
        key.as_str() == SPACE
            && [&groups.modified, &groups.deleted, &groups.recreated]
                .iter()
                .any(|ids| !ids.is_empty())
    });
    if another_space {
        let types = draftbuilder_ui::sheet::types();
        let objects = types.filter_map(|key| snapshot.iter_type(key).ok());
        return objects.flatten().map(|(_, object)| object.id).collect();
    }
    let mut open: Vec<ObjectId> = by_type
        .values()
        .flat_map(|g| {
            let live = g.created.iter().chain(&g.modified).chain(&g.recreated);
            live.chain(&g.deleted)
        })
        .copied()
        .collect();
    let mut seen: BTreeSet<ObjectId> = open.iter().copied().collect();
    let mut out = Vec::new();
    while let Some(id) = open.pop() {
        let owner = snapshot
            .resolve(id)
            .and_then(|handle| snapshot.get(handle))
            .ok()
            .and_then(|object| object.header.owner);
        // The entities of a definition are drawn on their own; only what refers to it changes.
        let referring = snapshot
            .referrers(id)
            .filter(|r| r.field != ReferenceField::Owner)
            .map(|r| r.source);
        for next in referring.chain(owner) {
            if seen.insert(next) {
                open.push(next);
                out.push(next);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::sync::Arc;

    use arc_command::{Invocation, Invoker, Permission, Session, Surface};

    use arc_doc::graph::Evaluators;
    use arc_doc::{Change, Document, DocumentConfig};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_dimension_is_drawn_again_when_its_line_or_its_style_changes() {
        let empty = Snapshot::empty(Arc::new(draftbuilder_commands::types().unwrap()));
        let evaluators = Arc::new(Evaluators::new());
        let document = Document::open(empty, evaluators, DocumentConfig::default()).unwrap();
        draftbuilder_commands::install(&document);
        let commands = draftbuilder_commands::registry().unwrap();
        let session = Session::new(
            Surface::Automation,
            [Permission::Edit, Permission::Read, Permission::FileRead],
        );
        let mut seed = 0;
        let mut run = |command: &str, params: serde_json::Value| {
            seed += 1;
            let invocation = Invocation {
                seed,
                ..Invocation::new(command, params)
            };
            let invoker = Invoker::new(&commands);
            invoker
                .invoke(&document, &session, invocation)
                .unwrap()
                .value
        };
        let id = |value: &serde_json::Value| value.as_str().unwrap().parse::<ObjectId>().unwrap();
        run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
        let style = run("draftbuilder.dimension.style", json!({"name": "Plan"}));
        let line = run(
            "draftbuilder.draw.line",
            json!({"points": [[0.0, 0.0], [30.0, 0.0]]}),
        );
        let other = run(
            "draftbuilder.draw.line",
            json!({"points": [[0.0, 50.0], [30.0, 50.0]]}),
        );
        let dimension = run(
            "draftbuilder.dimension.linear",
            json!({"measured": {"mode": "object", "object": line["ids"][0]}, "line": [15.0, 9.0],
                   "style": "Plan"}),
        );
        let snapshot = document.snapshot();
        for (changed, expected) in [
            (&line["ids"][0], true),
            (&style["id"], true),
            (&other["ids"][0], false),
        ] {
            let touched = [(id(changed), Change::Modified)].into();
            let changes = Changes::of_commit(&snapshot, &snapshot, &touched);
            let again = dependents(&snapshot, &changes);
            assert_eq!(again.contains(&id(&dimension["ids"][0])), expected);
        }
    }
}
