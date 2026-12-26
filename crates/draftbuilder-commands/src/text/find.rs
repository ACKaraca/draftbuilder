//! FIND (`draftbuilder.text.find`, typed `FIND`): finds a text in the single-line and paragraph
//! texts, the attribute values of block references, the texts of dimensions, multi-leaders and tables, selects the entities
//! that hold it and, when a replacement is given, replaces it in one undo step. A found text is
//! replaced inside one run of a paragraph, so the format of the runs stays; a text that starts in one
//! run and ends in another is not found.

use arc_base::{Limits, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::dimension::{self, DIMENSION};
use arc_draft::leader::{MULTILEADER, multi};
use arc_draft::table::{Content, TABLE, Table};
use arc_draft::text::{RICH_TEXT, TEXT, field, paragraphs_of, paragraphs_value, validate};
use arc_draft::types::{BLOCK_REF, SPACE, text_at};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{invalid, text};
use crate::block::attribute;
use crate::draw::create::{accept_all, done, machine};
use crate::error::Message;
use crate::modify::{entities, entity_key};
use crate::select::candidates::entities_of;

/// The most characters of a search text and of a replacement.
const MAX_CHARS: usize = 1000;

/// Where [`TextFindParams`] looks when no objects are given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindScope {
    /// The current space.
    #[default]
    Space,
    /// The model space and every layout.
    Drawing,
}

/// Parameters of `draftbuilder.text.find`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextFindParams {
    /// The text to find.
    #[schemars(length(min = 1, max = 1000))]
    pub find: String,
    /// The text to put in its place; absent only finds, empty removes the found text.
    #[serde(default)]
    pub replace: Option<String>,
    /// The entities to look in; absent looks in `scope`.
    #[serde(default)]
    pub objects: Option<Vec<IdParam>>,
    /// Where to look when no `objects` are given.
    #[serde(default)]
    pub scope: FindScope,
    /// Whether capital and small letters differ.
    #[serde(default)]
    pub match_case: bool,
    /// Whether only whole words count.
    #[serde(default)]
    pub whole_words: bool,
}

/// The result of `draftbuilder.text.find`.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct TextFound {
    /// The entities that held the text, selected after the command.
    pub objects: Vec<IdParam>,
    /// How many times the text was found.
    pub found: usize,
    /// How many of them were replaced.
    pub replaced: usize,
    /// The entities left as they are, because their layer is locked or because the text would be empty.
    pub kept: Vec<IdParam>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-text-find-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-text-find-description",
};
const FIND: Message = Message {
    message_id: "db-cmd-text-find-find",
};
const REPLACE: Message = Message {
    message_id: "db-cmd-text-find-replace",
};

/// A search text with its rules.
struct Search<'a> {
    text: &'a str,
    replace: Option<&'a str>,
    match_case: bool,
    whole_words: bool,
}

impl Search<'_> {
    /// The length in bytes of the search text at the start of `rest`, when it is there.
    fn length_at(&self, rest: &str) -> Option<usize> {
        if self.match_case {
            return rest.starts_with(self.text).then_some(self.text.len());
        }
        // The fold of names, one character at a time; a match ends at the end of a character.
        let mut wanted = self.text.chars().flat_map(char::to_uppercase).peekable();
        for (at, c) in rest.char_indices() {
            if wanted.peek().is_none() {
                return Some(at);
            }
            if !c.to_uppercase().all(|u| wanted.next() == Some(u)) {
                return None;
            }
        }
        wanted.peek().is_none().then_some(rest.len())
    }

    /// How often `text` holds the search text, and `text` with the replacement when one is given.
    fn apply(&self, text: &str) -> (usize, Option<String>) {
        let mut out = String::with_capacity(text.len());
        let mut found = 0;
        let mut at = 0;
        let mut before: Option<char> = None;
        while let Some(c) = text[at..].chars().next() {
            let rest = &text[at..];
            let hit = self.length_at(rest).filter(|length| {
                let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                !self.whole_words || !(word(before) || word(rest[*length..].chars().next()))
            });
            if let Some(length) = hit.filter(|length| *length > 0) {
                found += 1;
                out.push_str(self.replace.unwrap_or_default());
                before = rest[..length].chars().next_back();
                at += length;
            } else {
                out.push(c);
                before = Some(c);
                at += c.len_utf8();
            }
        }
        (found, (found > 0 && self.replace.is_some()).then_some(out))
    }
}

/// What one entity holds.
struct Hit {
    /// How often the text was found.
    found: usize,
    /// The fields with the replacement.
    changes: Vec<(&'static str, Value)>,
    /// Whether nothing would be left of the text.
    empty: bool,
}

/// Looks in one entity.
fn look(snapshot: &Snapshot, limits: &Limits, id: ObjectId, search: &Search<'_>) -> Result<Hit> {
    let object = snapshot.get(snapshot.resolve(id)?)?;
    let mut hit = Hit {
        found: 0,
        changes: Vec::new(),
        empty: false,
    };
    match entity_key(snapshot, id)?.as_str() {
        TEXT => {
            let (found, new) = search.apply(text_at(&object.values, field::CONTENT).unwrap_or(""));
            hit.found = found;
            if let Some(new) = new {
                hit.empty = new.is_empty();
                // The fields sit at places of the old characters.
                hit.changes.push(("fields", Value::List(Vec::new())));
                hit.changes.push(("content", Value::String(new)));
            }
        }
        RICH_TEXT => {
            let mut paragraphs = paragraphs_of(&object.values);
            let mut changed = false;
            for run in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                let (found, new) = search.apply(&run.text);
                hit.found += found;
                if let Some(new) = new {
                    run.text = new;
                    run.fields = Vec::new();
                    changed = true;
                }
            }
            if changed {
                validate(&paragraphs, limits)?;
                hit.empty = paragraphs
                    .iter()
                    .flat_map(|p| &p.runs)
                    .all(|r| r.text.is_empty());
                hit.changes
                    .push(("paragraphs", paragraphs_value(&paragraphs)));
            }
        }
        DIMENSION => {
            let text = text_at(&object.values, dimension::field::TEXT_OVERRIDE).unwrap_or("");
            let (found, new) = search.apply(text);
            hit.found = found;
            // An empty text gives the measured value back.
            hit.changes
                .extend(new.map(|t| ("text_override", Value::String(t))));
        }
        MULTILEADER => {
            let (found, new) = search.apply(text_at(&object.values, multi::TEXT).unwrap_or(""));
            hit.found = found;
            hit.empty = new.as_ref().is_some_and(String::is_empty);
            hit.changes.extend(new.map(|t| ("text", Value::String(t))));
        }
        TABLE => {
            let mut table = Table::from_values(&object.values);
            let mut changed = false;
            // Numbers and formulas are values, not texts.
            for cell in &mut table.cells {
                if let Content::Text { text, fields } = &mut cell.content {
                    let (found, new) = search.apply(text);
                    hit.found += found;
                    if let Some(new) = new {
                        *text = new;
                        fields.clear();
                        changed = true;
                    }
                }
            }
            if changed {
                table.validate(limits)?;
                hit.changes.extend(table.stored());
            }
        }
        BLOCK_REF => {
            let mut values = attribute::current(&object.values);
            let mut changed = false;
            for value in values.values_mut() {
                if let Value::String(text) = value {
                    let (found, new) = search.apply(text);
                    hit.found += found;
                    if let Some(new) = new {
                        *text = new;
                        changed = true;
                    }
                }
            }
            if changed {
                hit.changes.push(("attributes", Value::Map(values)));
            }
        }
        _ => {}
    }
    Ok(hit)
}

/// The entities to look in, in the order they were made.
fn places(ctx: &Context<'_>, p: &TextFindParams) -> Result<Vec<ObjectId>> {
    let snapshot = ctx.snapshot();
    if let Some(objects) = &p.objects {
        return entities(snapshot, ctx.limits(), objects);
    }
    let spaces: Vec<ObjectId> = match p.scope {
        FindScope::Space => crate::current_space(snapshot).into_iter().collect(),
        FindScope::Drawing => snapshot.iter_type(SPACE)?.map(|(_, o)| o.id).collect(),
    };
    let mut ids: Vec<ObjectId> = spaces
        .into_iter()
        .flat_map(|space| entities_of(snapshot, space))
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

fn run(ctx: &mut Context<'_>, p: TextFindParams) -> Result<TextFound> {
    if p.find.is_empty() || p.find.chars().count() > MAX_CHARS {
        return Err(invalid("find"));
    }
    if p.replace
        .as_ref()
        .is_some_and(|r| r.chars().count() > MAX_CHARS || r.chars().any(char::is_control))
    {
        return Err(invalid("replace"));
    }
    let search = Search {
        text: &p.find,
        replace: p.replace.as_deref(),
        match_case: p.match_case,
        whole_words: p.whole_words,
    };
    let snapshot = ctx.snapshot().clone();
    let mut out = TextFound::default();
    for id in places(ctx, &p)? {
        let hit = look(&snapshot, ctx.limits(), id, &search)?;
        if hit.found == 0 {
            continue;
        }
        out.found += hit.found;
        out.objects.push(IdParam(id));
        if hit.changes.is_empty() {
            continue;
        }
        if hit.empty || arc_draft::lock::check_entity(&snapshot, id).is_err() {
            out.kept.push(IdParam(id));
            continue;
        }
        for (name, value) in hit.changes {
            ctx.txn()?.modify(id, FieldPath::new(name), Some(value))?;
        }
        out.replaced += hit.found;
    }
    ctx.set_selection(out.objects.iter().map(|id| id.0).collect())?;
    Ok(out)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(find)) = state.answer("find") else {
        return Ok(Step::Ask(Prompt::new("find", FIND.message_id, text(1))));
    };
    let Some(PromptInput::Text(replace)) = state.answer("replace") else {
        return Ok(Step::Ask(
            Prompt::new("replace", REPLACE.message_id, text(0))
                .with_default(PromptInput::Text(String::new())),
        ));
    };
    // An empty answer only finds; the typed form removes a text with an empty `replace`.
    let replace = (!replace.is_empty()).then_some(replace);
    done(serde_json::json!({"find": find, "replace": replace}))
}

pub(super) fn spec() -> CommandSpec {
    super::spec("draftbuilder.text.find", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, accept_all))
}
