//! Block commands (area `block`): BLOCK ([`define`]) makes a definition of entities or replaces one,
//! INSERT ([`insert`]) places references of it, and [`attribute`] has ATTDEF, ATTEDIT and ATTSYNC, each as
//! a product command `draftbuilder.block.<name>`.
//!
//! Definitions, references and their drawing are the foundation's (`arc-draft`). The rows of the
//! capability document, with what each command supports, are in `docs/architecture/overview.md`.

pub(crate) mod attribute;
mod define;
mod insert;

use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, Context, Prompt, PromptInput, PromptState, Registry};
use arc_doc::Snapshot;
use arc_draft::types::BLOCK;

use crate::error::{Message, codes};
use crate::text::{style_named, text};
use crate::vocabulary::{Area, register_names};

/// The session key of the name of the block last defined or inserted.
const NAME: &str = "draftbuilder.remembered.block";

const NAME_PROMPT: Message = Message {
    message_id: "db-cmd-block-name",
};

/// The definition with the name, compared without regard to case.
fn block_named(snapshot: &Snapshot, name: &str) -> Result<ObjectId> {
    style_named(snapshot, BLOCK, name)
        .ok_or_else(|| Error::new(codes::BLOCK_UNKNOWN).with_detail("name", name))
}

/// Remembers the block for the prompts. A full settings store never fails the command.
fn remember(ctx: &mut Context<'_>, name: &str) {
    let _ = ctx.set_setting(NAME, serde_json::json!(name));
}

fn name_prompt() -> Prompt {
    Prompt::new("name", NAME_PROMPT.message_id, text(1))
}

/// The prompt for the name of a block of the drawing, offering the last one.
fn known_name_prompt(state: &PromptState<'_>) -> Prompt {
    let last = state
        .setting(NAME)
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|name| block_named(state.snapshot, name).is_ok());
    match last {
        Some(name) => name_prompt().with_default(PromptInput::Text(name)),
        None => name_prompt(),
    }
}

fn point_accept() -> Accept {
    Accept::Point {
        dims: arc_command::PointDims::Two,
    }
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let commands = define::specs().into_iter().chain(insert::specs());
    for command in commands.chain(attribute::specs()) {
        registry.register(command)?;
    }
    register_names(registry, Area::Block)
}
