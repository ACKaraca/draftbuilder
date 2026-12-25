//! PLOTSTYLE (`draftbuilder.plot.style`), area `plot`: how the objects of an index color look on paper,
//! kept in a plot style table that a layout or a plot names.
//!
//! The tables and their effect on the pens are the foundation's (`arc-draft`). A table is an object of the
//! drawing, and a DXF file carries it as a record of its own (`draftbuilder-io`, `plot_style`).

use std::collections::BTreeSet;

use arc_base::{Dimension, Error, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Header, Snapshot, SourceMap, Value};
use arc_draft::plot_style::{EndStyle, JoinStyle, PLOT_STYLE_TABLE, TableKind, style, table};
use arc_draft::types::{LINETYPE, MAX_LINEWEIGHT_MM, defaults, enum_at};
use arc_draft_dxf::fields::name_of;
use draftbuilder_io::plot_style::Record;
use draftbuilder_model::Handle;
use draftbuilder_model::database::{FORMAT, SOURCE_DOCUMENT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{done, keyword_of, machine, option};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::layer::{ColorParam, color_value};
use crate::text::style::check_name;
use crate::text::{invalid, style_named, text};

/// The session key of the name of the table last changed.
const NAME: &str = "draftbuilder.remembered.plot_style_table";

/// Parameters of `draftbuilder.plot.style`. The style replaces the one the colors had: what is left out
/// is the object's own.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlotStyleParams {
    /// The name of the table, compared without regard to case; a table that does not exist is made.
    #[schemars(length(min = 1, max = 255))]
    pub table: String,
    /// The index colors, 1 to 255, whose objects plot in the style; every index color when absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255), inner(range(min = 1, max = 255)))]
    pub colors: Option<Vec<u8>>,
    /// The color on paper.
    #[serde(default)]
    pub pen: Option<ColorParam>,
    /// The width on paper in millimeters.
    #[serde(default)]
    pub lineweight: Option<f64>,
    /// The ink in percent: 100 is the full color, 0 leaves the paper white. 100 when absent.
    #[serde(default)]
    pub screening: Option<f64>,
    /// The ends of lines; `butt` when absent.
    #[serde(default)]
    pub end: EndStyle,
    /// The corners of lines; `miter` when absent.
    #[serde(default)]
    pub join: JoinStyle,
}

/// The result of `draftbuilder.plot.style`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlotStyleResult {
    /// The table.
    pub id: IdParam,
    /// Whether the command made it.
    pub created: bool,
}

const LABEL: Message = Message {
    message_id: "db-cmd-plot-style-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-plot-style-description",
};
const TABLE: Message = Message {
    message_id: "db-cmd-plot-style-table",
};
const COLORS: Message = Message {
    message_id: "db-cmd-plot-style-colors",
};
const PEN: Message = Message {
    message_id: "db-cmd-plot-style-pen",
};
const LINEWEIGHT: Message = Message {
    message_id: "db-cmd-plot-style-lineweight",
};
const SCREENING: Message = Message {
    message_id: "db-cmd-plot-style-screening",
};
const OPTION_ALL: Message = Message {
    message_id: "db-cmd-plot-style-option-all",
};
const OPTION_BLACK: Message = Message {
    message_id: "db-cmd-plot-style-option-black",
};
const OPTION_OBJECT: Message = Message {
    message_id: "db-cmd-plot-style-option-object",
};

/// The stored name of the table `name`, compared without regard to case.
///
/// # Errors
///
/// `db.cmd.plot_style_table_unknown` when the drawing has no such table.
pub(crate) fn stored_name(snapshot: &Snapshot, name: &str) -> Result<String> {
    let id = style_named(snapshot, PLOT_STYLE_TABLE, name);
    id.and_then(|id| name_of(snapshot, Some(id)))
        .ok_or_else(|| Error::new(codes::PLOT_STYLE_TABLE_UNKNOWN).with_detail("name", name))
}

/// The number of tables in the drawing.
pub(crate) fn count(snapshot: &Snapshot) -> usize {
    snapshot
        .iter_type(PLOT_STYLE_TABLE)
        .map_or(0, Iterator::count)
}

/// The most tables an opened file brings; the rest are reported.
const MAX_TABLES: usize = 1024;

/// Creates the tables of `records` with their handles and returns how many could not be read. Of two
/// tables whose names differ only by case, the first one counts.
pub(crate) fn load(ctx: &mut Context<'_>, records: &[Record]) -> Result<u64> {
    let mut unread = records.len().saturating_sub(MAX_TABLES) as u64;
    for record in records.iter().take(MAX_TABLES) {
        let snapshot = ctx.snapshot().clone();
        let values = record.values(|name| style_named(&snapshot, LINETYPE, name));
        let values = values.filter(|values| match values.get(table::NAME) {
            Some(Some(Value::String(name))) => {
                style_named(&snapshot, PLOT_STYLE_TABLE, name).is_none()
            }
            _ => false,
        });
        let Some(values) = values else {
            unread += 1;
            continue;
        };
        let id = ctx.new_id();
        let txn = ctx.txn()?;
        txn.create(PLOT_STYLE_TABLE, id, Header::default(), values)?;
        // A handle that another object of a damaged file has stays with that object.
        let mut map = SourceMap::of(txn.snapshot());
        if let Some(handle) = record.handle.map(Handle::to_hex)
            && map.resolve(FORMAT, SOURCE_DOCUMENT, &handle).is_none()
        {
            map.bind(txn, FORMAT, SOURCE_DOCUMENT, &handle, id)?;
        }
    }
    Ok(unread)
}

/// The index of a style record.
fn index_of(record: &Value) -> Option<i64> {
    match record {
        Value::Record(fields) => match fields.get(style::INDEX) {
            Some(Some(Value::I64(index))) => Some(*index),
            _ => None,
        },
        _ => None,
    }
}

fn run(ctx: &mut Context<'_>, p: PlotStyleParams) -> Result<PlotStyleResult> {
    check_name(&p.table)?;
    let colors: BTreeSet<u8> = match p.colors {
        Some(colors) => colors.into_iter().collect(),
        None => (1..=255).collect(),
    };
    if colors.is_empty() || colors.contains(&0) {
        return Err(invalid("colors"));
    }
    if p.lineweight
        .is_some_and(|w| !(0.0..=MAX_LINEWEIGHT_MM).contains(&w))
    {
        return Err(invalid("lineweight"));
    }
    let screening = p.screening.unwrap_or(100.0);
    if !(0.0..=100.0).contains(&screening) {
        return Err(invalid("screening"));
    }
    let pen = p.pen.map(color_value).transpose()?;
    let snapshot = ctx.snapshot().clone();
    let existing = style_named(&snapshot, PLOT_STYLE_TABLE, &p.table);
    let mut styles = Vec::new();
    if let Some(id) = existing {
        let values = &snapshot.get(snapshot.resolve(id)?)?.values;
        if enum_at(values, table::KIND) == Some(TableKind::Named as u32) {
            return Err(invalid("table"));
        }
        if let Some(Some(Value::List(stored))) = values.get(table::STYLES) {
            let replaced = |r: &&Value| {
                index_of(r).is_some_and(|i| u8::try_from(i).is_ok_and(|i| colors.contains(&i)))
            };
            styles.extend(stored.iter().filter(|r| !replaced(r)).cloned());
        }
    }
    styles.extend(colors.iter().map(|index| {
        Value::Record(vec![
            None,
            Some(Value::I64(i64::from(*index))),
            pen.clone(),
            p.lineweight.map(Value::F64),
            Some(Value::F64(screening)),
            None,
            Some(Value::Enum(p.end as u32)),
            Some(Value::Enum(p.join as u32)),
        ])
    }));
    styles.sort_by_key(index_of);
    let styles = Value::List(styles);
    let id = match existing {
        Some(id) => {
            ctx.txn()?
                .modify(id, FieldPath::new("styles"), Some(styles))?;
            id
        }
        None => {
            let mut values = defaults(snapshot.registry(), PLOT_STYLE_TABLE);
            for (index, value) in [
                (table::NAME, Value::String(p.table.clone())),
                (table::STYLES, styles),
            ] {
                if let Some(slot) = values.get_mut(index) {
                    *slot = Some(value);
                }
            }
            let id = ctx.new_id();
            ctx.txn()?
                .create(PLOT_STYLE_TABLE, id, Header::default(), values)?;
            id
        }
    };
    // A full settings store never fails the command.
    let _ = ctx.set_setting(NAME, serde_json::json!(p.table));
    Ok(PlotStyleResult {
        id: IdParam(id),
        created: existing.is_none(),
    })
}

/// The index colors of a typed list of numbers and ranges, as in `1,3,10-20`.
fn colors_of(typed: &str) -> Result<BTreeSet<u8>> {
    let number = |text: &str| match text.trim().parse::<u8>() {
        Ok(index) if index > 0 => Ok(index),
        _ => Err(invalid("colors")),
    };
    let mut colors = BTreeSet::new();
    for part in typed.split(',') {
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        let (from, to) = (number(from)?, number(to)?);
        if from > to {
            return Err(invalid("colors"));
        }
        colors.extend(from..=to);
    }
    Ok(colors)
}

/// The prompt for the name of a table, offering the one last changed, else `default`.
fn table_prompt(state: &PromptState<'_>) -> Prompt {
    let prompt = Prompt::new("table", TABLE.message_id, text(1));
    let last = state
        .setting(NAME)
        .and_then(|name| stored_name(state.snapshot, name.as_str()?).ok());
    match last {
        Some(name) => prompt.with_default(PromptInput::Text(name)),
        None => prompt,
    }
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("table") else {
        return Ok(Step::Ask(table_prompt(state)));
    };
    let ask = |key: &str, message: Message, accept: Accept, (word, label): (&str, Message)| {
        let words = Accept::keywords([option(word, label, word.chars().next())]);
        let prompt = Prompt::new(key, message.message_id, accept).or(words);
        Ok(Step::Ask(
            prompt.with_default(PromptInput::Keyword(word.to_owned())),
        ))
    };
    let number = |min: f64, max: f64, integer: bool| Accept::Number {
        dimension: Dimension::NONE,
        min: Some(min),
        max: Some(max),
        integer,
    };
    let colors = match state.answer("colors") {
        None => return ask("colors", COLORS, text(1), ("all", OPTION_ALL)),
        Some(PromptInput::Text(typed)) => Some(colors_of(typed)?),
        Some(_) => None,
    };
    let pen = match state.answer("pen") {
        None => {
            let words = [
                option("black", OPTION_BLACK, Some('b')),
                option("object", OPTION_OBJECT, Some('o')),
            ];
            return Ok(Step::Ask(
                Prompt::new("pen", PEN.message_id, number(1.0, 255.0, true))
                    .or(Accept::keywords(words))
                    .with_default(PromptInput::Keyword("black".to_owned())),
            ));
        }
        Some(PromptInput::Number(index)) => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the prompt admits whole numbers from 1 to 255"
            )]
            let index = index.value() as u8;
            serde_json::json!(index)
        }
        Some(input) if keyword_of(input) == Some("black") => serde_json::json!([0, 0, 0]),
        Some(_) => serde_json::Value::Null,
    };
    if state.answer("lineweight").is_none() {
        let accept = number(0.0, MAX_LINEWEIGHT_MM, false);
        return ask("lineweight", LINEWEIGHT, accept, ("object", OPTION_OBJECT));
    }
    let Some(screening) = crate::modify::number_answer(state, "screening") else {
        let full = PromptInput::Number(arc_base::Quantity::new(100.0, Dimension::NONE));
        return Ok(Step::Ask(
            Prompt::new("screening", SCREENING.message_id, number(0.0, 100.0, false))
                .with_default(full),
        ));
    };
    done(serde_json::json!({
        "table": name, "colors": colors, "pen": pen, "screening": screening,
        "lineweight": crate::modify::number_answer(state, "lineweight")
    }))
}

fn check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("table", PromptInput::Text(name)) => check_name(name),
        ("colors", PromptInput::Text(typed)) => colors_of(typed).map(|_| ()),
        _ => Ok(()),
    }
}

/// The command of the module.
pub(crate) fn command() -> CommandSpec {
    spec("draftbuilder.plot.style", LABEL, DESCRIPTION, run).with_prompt(machine(next, check))
}
