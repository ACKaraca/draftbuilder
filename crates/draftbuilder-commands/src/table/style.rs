//! TABLESTYLE (`draftbuilder.table.style`): creates the table style of a name, or changes the values given
//! of the style that has it. Every table that uses the style follows.

use arc_base::Result;
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::style::TABLE_STYLE;
use arc_draft::table::TABLE;
use arc_draft::text::DEFAULT_HEIGHT;
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{CURRENT_STYLE, STYLE};
use crate::draw::create::{done, from_meters, machine, meters_per_unit};
use crate::error::Message;
use crate::leader::{StyleResult, remembered, style_values};
use crate::text::style::{check_name, named_or_new};
use crate::text::{invalid, style_named, style_of, text};

/// The names of the row formats, in the order of the row types.
const ROWS: [&str; 3] = ["title", "header", "data"];

/// Where the text of a cell is.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CellAlign {
    /// At the left edge.
    Left,
    /// In the middle.
    Center,
    /// At the right edge.
    Right,
}

/// The format of the rows of one type.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowStyle {
    /// The name of the text style.
    #[serde(default)]
    pub text_style: Option<String>,
    /// The height of the text in drawing units, above zero.
    #[serde(default)]
    pub text_height: Option<f64>,
    /// Where the text is.
    #[serde(default)]
    pub align: Option<CellAlign>,
    /// Whether the cells have borders.
    #[serde(default)]
    pub borders: Option<bool>,
    /// The number of decimals of numbers and results.
    #[serde(default)]
    #[schemars(range(max = 8))]
    pub decimals: Option<u8>,
}

/// Parameters of `draftbuilder.table.style`. A value left out keeps the style's, or takes the default in
/// a new style.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TableStyleParams {
    /// The name, compared without regard to case.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
    /// The space between the content and the edges of a cell, in drawing units.
    #[serde(default)]
    pub margin: Option<f64>,
    /// The format of title rows.
    #[serde(default)]
    pub title: Option<RowStyle>,
    /// The format of header rows.
    #[serde(default)]
    pub header: Option<RowStyle>,
    /// The format of data rows.
    #[serde(default)]
    pub data: Option<RowStyle>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-table-style-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-table-style-description",
};
const TITLE_HEIGHT: Message = Message {
    message_id: "db-cmd-table-style-title-height",
};
const HEADER_HEIGHT: Message = Message {
    message_id: "db-cmd-table-style-header-height",
};
const DATA_HEIGHT: Message = Message {
    message_id: "db-cmd-table-style-data-height",
};
const MARGIN: Message = Message {
    message_id: "db-cmd-table-style-margin",
};

/// The sizes of a table style.
pub(super) struct Format {
    /// The text heights of the row types.
    pub(super) heights: [f64; 3],
    /// The margin of the cells.
    pub(super) margin: f64,
}

/// The stored fields of a row format, with every one of them there.
fn row_fields(reader: &Reader<'_>, name: &str) -> Vec<Option<Value>> {
    let mut fields = match reader.get(name) {
        Some(Value::Record(fields)) => fields.clone(),
        _ => Vec::new(),
    };
    let defaults = [
        None,
        Some(Value::F64(DEFAULT_HEIGHT)),
        Some(Value::Enum(0)),
        Some(Value::Bool(true)),
        Some(Value::String(String::new())),
    ];
    fields.resize(defaults.len(), None);
    for (field, default) in fields.iter_mut().zip(defaults) {
        if field.is_none() {
            *field = default;
        }
    }
    fields
}

impl Format {
    /// The sizes in the stored `values` of a style.
    pub(super) fn of(snapshot: &Snapshot, values: &[Option<Value>]) -> Self {
        let reader = Reader::new(snapshot.registry(), TABLE_STYLE, values);
        let height = |name| match row_fields(&reader, name).get(1) {
            Some(Some(Value::F64(h))) if *h > 0.0 => *h,
            _ => DEFAULT_HEIGHT,
        };
        Self {
            heights: ROWS.map(height),
            margin: reader.f64_or("cell_margin", 1.0),
        }
    }
}

fn run(ctx: &mut Context<'_>, p: TableStyleParams) -> Result<StyleResult> {
    check_name(&p.name)?;
    if p.margin.is_some_and(|m| !m.is_finite() || m < 0.0) {
        return Err(invalid("margin"));
    }
    let (id, created) = named_or_new(ctx, TABLE_STYLE, TABLE, &p.name)?;
    let snapshot = ctx.txn()?.snapshot().clone();
    let values = style_values(&snapshot, TABLE_STYLE, Some(id));
    let stored = Reader::new(snapshot.registry(), TABLE_STYLE, &values);
    let mut changes: Vec<(&str, Value)> = Vec::new();
    changes.extend(p.margin.map(|m| ("cell_margin", Value::F64(m))));
    for (name, row) in ROWS.into_iter().zip([p.title, p.header, p.data]) {
        let Some(row) = row else { continue };
        if row.text_height.is_some_and(|h| !h.is_finite() || h <= 0.0) {
            return Err(invalid("text_height"));
        }
        if row.decimals.is_some_and(|d| d > 8) {
            return Err(invalid("decimals"));
        }
        let new = [
            style_of(&snapshot, row.text_style.as_deref())?.map(Value::Reference),
            row.text_height.map(Value::F64),
            row.align.map(|a| Value::Enum(a as u32)),
            row.borders.map(Value::Bool),
            row.decimals.map(|d| Value::String(d.to_string())),
        ];
        let mut fields = row_fields(&stored, name);
        for (field, new) in fields.iter_mut().zip(new) {
            if new.is_some() {
                *field = new;
            }
        }
        changes.push((name, Value::Record(fields)));
    }
    let txn = ctx.txn()?;
    for (name, value) in changes {
        txn.modify(id, FieldPath::new(name), Some(value))?;
    }
    // A full settings store never fails the command.
    let _ = ctx.set_setting(CURRENT_STYLE, serde_json::json!(p.name));
    Ok(StyleResult {
        id: IdParam(id),
        created,
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        let mut prompt = Prompt::new("name", STYLE.message_id, text(1));
        if let Some(current) = remembered(state, CURRENT_STYLE, TABLE_STYLE) {
            prompt = prompt.with_default(PromptInput::Text(current));
        }
        return Ok(Step::Ask(prompt));
    };
    // The defaults of the prompts are the values of the style, or of a new one.
    let snapshot = state.snapshot;
    let style = style_named(snapshot, TABLE_STYLE, name);
    let format = Format::of(snapshot, &style_values(snapshot, TABLE_STYLE, style));
    let [title, header, data] = format.heights;
    let mut told = [0.0; 4];
    for (slot, (key, message, old)) in told.iter_mut().zip([
        ("title", TITLE_HEIGHT, title),
        ("header", HEADER_HEIGHT, header),
        ("data", DATA_HEIGHT, data),
        ("margin", MARGIN, format.margin),
    ]) {
        let Some(PromptInput::Distance(meters)) = state.answer(key) else {
            return Ok(Step::Ask(
                Prompt::new(key, message.message_id, Accept::distance())
                    .with_default(PromptInput::Distance(old * meters_per_unit(snapshot))),
            ));
        };
        *slot = from_meters(snapshot, *meters);
    }
    let [title, header, data, margin] = told;
    done(serde_json::json!({
        "name": name, "margin": margin, "title": {"text_height": title},
        "header": {"text_height": header}, "data": {"text_height": data}
    }))
}

fn check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "name" => check_name(name),
        PromptInput::Distance(d) if *d < 0.0 || (*d == 0.0 && prompt.key != "margin") => {
            Err(invalid(&prompt.key))
        }
        _ => Ok(()),
    }
}

pub(super) fn spec() -> CommandSpec {
    crate::draw::spec("draftbuilder.table.style", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, check))
}
