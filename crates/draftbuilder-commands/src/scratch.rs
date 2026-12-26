//! A drawing of its own that a command works in: the content of a file that is read, or of one that is
//! written. It lives in memory only and goes away with the command.

use std::sync::{Arc, Mutex, PoisonError};

use arc_base::{Error, Result};
use arc_command::{
    CommandSpec, Context, Invocation, Invoker, Permission, Registry, Session, UndoBehavior,
};
use arc_doc::graph::Evaluators;
use arc_doc::{Document, DocumentConfig, Snapshot};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Message;

const ID: &str = "draftbuilder.scratch.fill";
const LABEL: Message = Message {
    message_id: "db-cmd-scratch-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-scratch-description",
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct NoResult {}

fn missing() -> Error {
    Error::new(arc_command::error::codes::RESULT_INVALID)
}

/// Runs `fill` in one transaction of a new, empty drawing with the limits, the clock and the folders of
/// `session`, and returns the drawing and what `fill` returned.
///
/// # Errors
///
/// The errors of `fill` and of the validators of a drawing.
// shortcut: Escape does not stop `fill`; pass the token of the caller when a file takes long to plan.
pub(crate) fn scratch<R: Send + 'static>(
    session: &Session,
    fill: impl FnOnce(&mut Context<'_>) -> Result<R> + Send + 'static,
) -> Result<(Snapshot, R)> {
    let document = Document::open(
        Snapshot::empty(Arc::new(crate::types()?)),
        Arc::new(Evaluators::new()),
        DocumentConfig {
            workers: 0,
            ..DocumentConfig::default()
        },
    )?;
    crate::install(&document);
    let fill = Mutex::new(Some(fill));
    let made = Arc::new(Mutex::new(None));
    let out = made.clone();
    let mut registry = Registry::new();
    registry.register(
        CommandSpec::new(
            ID,
            LABEL.message_id,
            DESCRIPTION.message_id,
            move |ctx: &mut Context<'_>, _: NoParams| {
                let fill = fill
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()
                    .ok_or_else(missing)?;
                let result = fill(ctx)?;
                *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
                Ok(NoResult {})
            },
        )
        .with_undo(UndoBehavior::Undoable)
        .with_permissions([Permission::Edit]),
    )?;
    let mut session = session.clone();
    // `fill` may read files when the caller may.
    session.permissions.retain(|p| *p == Permission::FileRead);
    session
        .permissions
        .extend([Permission::Read, Permission::Edit]);
    let invocation = Invocation {
        seed: crate::fresh_seed(),
        ..Invocation::new(ID, serde_json::json!({}))
    };
    Invoker::new(&registry).invoke(&document, &session, invocation)?;
    let made = made.lock().unwrap_or_else(PoisonError::into_inner).take();
    Ok((document.snapshot(), made.ok_or_else(missing)?))
}
