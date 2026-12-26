//! TEXTEDIT (`draftbuilder.text.edit`, typed `TEXTEDIT`): replaces the characters of a single-line
//! or a paragraph text, or the text of a multi-leader. A paragraph whose text does not change keeps its runs; a changed one keeps
//! the paragraph format and takes the character format of its first run.

use arc_base::Result;
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Value};
use arc_draft::leader::MULTILEADER;
use arc_draft::text::{
    Paragraph, RICH_TEXT, Run, Stack, TEXT, field, paragraphs_of, paragraphs_value, validate,
};
use arc_draft::types::text_at;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{MAX_LINES, Told, invalid, text};
use crate::draw::create::{accept_all, done, machine};
use crate::error::Message;
use crate::leader::text_of;
use crate::modify::transform::Changed;
use crate::modify::{entity_key, refuse_locked};

/// Parameters of `draftbuilder.text.edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextEditParams {
    /// The single-line or paragraph text, or the multi-leader.
    pub object: IdParam,
    /// The new text: one line for a single-line text, one line per paragraph for a paragraph text.
    #[schemars(length(min = 1, max = 1000))]
    pub lines: Vec<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-text-edit-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-text-edit-description",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-text-edit-object",
};
const CONTENT: Message = Message {
    message_id: "db-cmd-text-edit-content",
};

/// The text of a paragraph, its runs joined.
fn plain(paragraph: &Paragraph) -> String {
    paragraph.runs.iter().map(|r| r.text.as_str()).collect()
}

/// `old` with its text replaced by `lines`, one paragraph each. A line beyond the last paragraph
/// takes the format of the last one.
fn edited(old: &[Paragraph], lines: Vec<String>) -> Vec<Paragraph> {
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let source = old.get(index).or(old.last()).cloned().unwrap_or_default();
            if plain(&source) == line {
                return source;
            }
            let run = Run {
                text: line,
                stack: Stack::None,
                denominator: None,
                fields: Vec::new(),
                ..source.runs.first().cloned().unwrap_or_default()
            };
            Paragraph {
                runs: vec![run],
                ..source
            }
        })
        .collect()
}

fn run(ctx: &mut Context<'_>, p: TextEditParams) -> Result<Changed> {
    let id = p.object.0;
    let snapshot = ctx.snapshot().clone();
    let key = entity_key(&snapshot, id)?;
    refuse_locked(&snapshot, &[id])?;
    if p.lines.is_empty() || p.lines.len() > MAX_LINES {
        return Err(invalid("lines"));
    }
    let object = snapshot.get(snapshot.resolve(id)?)?;
    match key.as_str() {
        TEXT => {
            let [line] = p.lines.as_slice() else {
                return Err(invalid("lines"));
            };
            if line.is_empty() {
                return Err(invalid("lines"));
            }
            if text_at(&object.values, field::CONTENT) != Some(line) {
                let txn = ctx.txn()?;
                // The fields sit at places of the old characters.
                txn.modify(id, FieldPath::new("fields"), Some(Value::List(Vec::new())))?;
                let value = Value::String(line.clone());
                txn.modify(id, FieldPath::new("content"), Some(value))?;
            }
        }
        RICH_TEXT => {
            let old = paragraphs_of(&object.values);
            let new = edited(&old, p.lines);
            validate(&new, ctx.limits())?;
            if new != old {
                let value = paragraphs_value(&new);
                ctx.txn()?
                    .modify(id, FieldPath::new("paragraphs"), Some(value))?;
            }
        }
        MULTILEADER => {
            let text = text_of(&p.lines)?;
            let txn = ctx.txn()?;
            // A leader that showed a block shows the text from now on.
            txn.modify(id, FieldPath::new("content"), Some(Value::Enum(0)))?;
            txn.modify(id, FieldPath::new("text"), Some(Value::String(text)))?;
        }
        _ => {
            return Err(
                arc_base::Error::new(arc_draft::error::codes::OBJECT_WRONG_TYPE)
                    .with_detail("id", id.to_string()),
            );
        }
    }
    ctx.set_selection(vec![id])?;
    Ok(Changed {
        objects: vec![p.object],
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Pick(object)) = state.answer("object") else {
        return Ok(Step::Ask(Prompt::new(
            "object",
            OBJECT.message_id,
            Accept::Pick {
                types: [TEXT, RICH_TEXT, MULTILEADER].map(str::to_owned).to_vec(),
            },
        )));
    };
    let snapshot = state.snapshot;
    if entity_key(snapshot, *object)? == TEXT {
        let Some(PromptInput::Text(line)) = state.answer("content") else {
            let stored = snapshot.get(snapshot.resolve(*object)?)?;
            let content = text_at(&stored.values, field::CONTENT).unwrap_or_default();
            return Ok(Step::Ask(
                Prompt::new("content", CONTENT.message_id, text(1))
                    .with_default(PromptInput::Text(content.to_owned())),
            ));
        };
        return done(serde_json::json!({"object": object.to_string(), "lines": [line]}));
    }
    let told = Told::new(state);
    if !told.ended {
        return Ok(Step::Ask(told.line_prompt()));
    }
    done(serde_json::json!({"object": object.to_string(), "lines": told.lines}))
}

pub(super) fn spec() -> CommandSpec {
    super::spec("draftbuilder.text.edit", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, accept_all))
}
