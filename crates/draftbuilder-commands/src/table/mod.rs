//! Tables: TABLE (`draftbuilder.table.create`) makes one, TABLEDIT (`draftbuilder.table.edit`) writes its
//! cells, TABLEMODIFY (`draftbuilder.table.modify`) changes its rows, columns and merged cells, and
//! TABLESTYLE ([`style`]) creates and changes table styles. The entity, its formulas and its drawing are
//! the foundation's (`arc-draft`).
//!
//! A cell has the name of its column and row, `B3`. What is typed into one is a [`formula`] after `=`, a
//! number when it reads as one, else a text; a text that starts with `'` is one without that mark.

mod formula;
mod style;

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, Context, IdParam, Prompt, PromptInput, PromptState, Registry, Step};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::style::TABLE_STYLE;
use arc_draft::table::{
    Content, MAX_COLUMNS, MAX_ROWS, Row, RowKind, TABLE, Table, cell_name, field, parse_cell,
    place_rows,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::block::block_named;
use crate::draw::create::{
    CheckFn, Created, Creator, OPTION_END, accept_all, done, drawing_point, from_meters,
    keyword_of, machine, meters_per_unit, option, point_of,
};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::leader::{remembered, style_values, used_style};
use crate::modify::transform::Changed;
use crate::modify::{count_accept, count_answer, entity_key, keyword_answer, point, refuse_locked};
use crate::text::{check_finite, invalid, text};
use crate::tolerance::drafting;
use crate::vocabulary::{Area, register_names};

/// The session key of the name of the table style used last, which the prompts use.
const CURRENT_STYLE: &str = "draftbuilder.remembered.table_style";
/// The width of a new column in text heights.
const COLUMN_HEIGHTS: f64 = 20.0;
/// The height of a line of text, with the space above and below it, in text heights.
const LINE_HEIGHTS: f64 = 5.0 / 3.0;

/// Parameters of `draftbuilder.table.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TableParams {
    /// The top left corner, in drawing units.
    pub position: [f64; 2],
    /// The number of columns.
    #[schemars(range(min = 1, max = 64))]
    pub columns: usize,
    /// The number of data rows, below the title and the header.
    #[schemars(range(min = 1, max = 1000))]
    pub rows: usize,
    /// Whether the first row is a title across all columns.
    #[serde(default = "yes")]
    pub title: bool,
    /// Whether a header row is above the data rows.
    #[serde(default = "yes")]
    pub header: bool,
    /// The contents, row by row from the top and with the title and the header, as they are typed into the
    /// cells: `=` starts a formula. A row may be shorter than the table.
    #[serde(default)]
    #[schemars(length(max = 1024))]
    pub cells: Vec<Vec<String>>,
    /// The width of each column in drawing units; absent, 20 text heights.
    #[serde(default)]
    pub column_width: Option<f64>,
    /// The height of each row in drawing units; absent, what a line of its text needs.
    #[serde(default)]
    pub row_height: Option<f64>,
    /// The rotation in radians.
    #[serde(default)]
    pub rotation: f64,
    /// The name of a table style; absent, the style `Standard` when the drawing has it.
    #[serde(default)]
    pub style: Option<String>,
}

fn yes() -> bool {
    true
}

/// A cell and its new content.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellText {
    /// The name of the cell, such as `B3`.
    pub cell: String,
    /// The content as it is typed: `=` starts a formula, an empty one clears the cell.
    #[serde(default)]
    #[schemars(length(max = 4096))]
    pub text: String,
    /// The name of a block to show in place of a text.
    #[serde(default)]
    pub block: Option<String>,
    /// The scale of the block, above zero; 1 when absent.
    #[serde(default)]
    pub block_scale: Option<f64>,
}

/// Parameters of `draftbuilder.table.edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TableEditParams {
    /// The table.
    pub object: IdParam,
    /// The cells to write. A cell of a merged range stands for the range.
    #[schemars(length(min = 1, max = 16384))]
    pub cells: Vec<CellText>,
}

/// What `draftbuilder.table.modify` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Inserts a data row above the cell.
    RowAbove,
    /// Inserts a data row below the cell.
    RowBelow,
    /// Inserts a column to the left of the cell.
    ColumnLeft,
    /// Inserts a column to the right of the cell.
    ColumnRight,
    /// Deletes the row of the cell.
    DeleteRow,
    /// Deletes the column of the cell.
    DeleteColumn,
    /// Merges the cells between `cell` and `to`. The content of the first one stays.
    Merge,
    /// Separates the merged cells.
    Unmerge,
    /// Sets the height of the row to `size`.
    RowHeight,
    /// Sets the width of the column to `size`.
    ColumnWidth,
}

/// Parameters of `draftbuilder.table.modify`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TableModifyParams {
    /// The table.
    pub object: IdParam,
    /// The change.
    pub action: Action,
    /// The name of the cell where it happens, such as `B3`.
    pub cell: String,
    /// The opposite corner of the cells to merge.
    #[serde(default)]
    pub to: Option<String>,
    /// The new height or width, in drawing units and above zero.
    #[serde(default)]
    pub size: Option<f64>,
}

const CREATE_LABEL: Message = Message {
    message_id: "db-cmd-table-create-label",
};
const CREATE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-table-create-description",
};
const EDIT_LABEL: Message = Message {
    message_id: "db-cmd-table-edit-label",
};
const EDIT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-table-edit-description",
};
const MODIFY_LABEL: Message = Message {
    message_id: "db-cmd-table-modify-label",
};
const MODIFY_DESCRIPTION: Message = Message {
    message_id: "db-cmd-table-modify-description",
};
const COLUMNS: Message = Message {
    message_id: "db-cmd-table-columns",
};
const ROWS: Message = Message {
    message_id: "db-cmd-table-rows",
};
const POSITION: Message = Message {
    message_id: "db-cmd-table-position",
};
const STYLE: Message = Message {
    message_id: "db-cmd-table-style-name",
};
const OPTION_STYLE: Message = Message {
    message_id: "db-cmd-table-option-style",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-table-object",
};
const CELL: Message = Message {
    message_id: "db-cmd-table-cell",
};
const OTHER_CELL: Message = Message {
    message_id: "db-cmd-table-other-cell",
};
const CELL_NAME: Message = Message {
    message_id: "db-cmd-table-cell-name",
};
const OPTION_NAME: Message = Message {
    message_id: "db-cmd-table-option-name",
};
const CONTENT: Message = Message {
    message_id: "db-cmd-table-content",
};
const ACTION: Message = Message {
    message_id: "db-cmd-table-action",
};
const SIZE: Message = Message {
    message_id: "db-cmd-table-size",
};

/// The height of a new row of text of the height `text`, with the margin of the cells.
fn line_height(text: f64, margin: f64) -> f64 {
    text * LINE_HEIGHTS + 2.0 * margin
}

/// The content typed as `text`; `None` for an empty one.
fn content(text: &str) -> Option<Content> {
    let plain = |text: &str| Content::Text {
        text: text.to_owned(),
        fields: Vec::new(),
    };
    if let Some(text) = text.strip_prefix('\'') {
        return Some(plain(text));
    }
    if let Some(formula) = text.strip_prefix('=') {
        return Some(Content::Formula(formula::expression(formula)));
    }
    if text.trim().is_empty() {
        return None;
    }
    // `007`, `+1`, `inf` and `1e5` are texts: they are names and codes more often than numbers.
    let number = text.trim();
    let digits = number.strip_prefix('-').unwrap_or(number);
    let plain_number = digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.ends_with(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && (digits == "0" || digits.starts_with("0.") || !digits.starts_with('0'));
    match number.parse() {
        Ok(value) if plain_number => Some(Content::Number(value)),
        _ => Some(plain(text)),
    }
}

/// What is typed to get the content of a cell again.
fn typed(table: &Table, (row, column): (usize, usize)) -> String {
    match table.cell(row, column).map(|c| &c.content) {
        Some(Content::Text { text, .. }) => match content(text) {
            Some(Content::Text { text: same, .. }) if same == *text => text.clone(),
            _ => format!("'{text}"),
        },
        Some(Content::Number(v)) => v.to_string(),
        Some(Content::Formula(f)) => format!("={f}"),
        Some(Content::Block { .. }) | None => String::new(),
    }
}

/// The table `id`.
fn table_of(snapshot: &Snapshot, id: ObjectId) -> Result<Table> {
    if entity_key(snapshot, id)? != TABLE {
        return Err(Error::new(arc_draft::error::codes::OBJECT_WRONG_TYPE)
            .with_detail("id", id.to_string()));
    }
    Ok(Table::from_values(
        &snapshot.get(snapshot.resolve(id)?)?.values,
    ))
}

/// The cell named `name`: of a merged range, the one that has the content.
fn cell_at(table: &Table, name: &str) -> Result<(usize, usize)> {
    let refused = || invalid("cell").with_detail("cell", name);
    let (row, column) = parse_cell(&name.trim().to_ascii_uppercase()).ok_or_else(refused)?;
    if row >= table.rows.len() || column >= table.widths.len() {
        return Err(refused());
    }
    Ok(first_of(table, (row, column)))
}

fn first_of(table: &Table, (row, column): (usize, usize)) -> (usize, usize) {
    let merge = table.merge_at(row, column);
    merge.map_or((row, column), |m| (m.row, m.column))
}

/// The cell that `at` is in.
fn cell_under(table: &Table, at: Point2) -> Option<(usize, usize)> {
    let d = at - table.position;
    let (sin, cos) = table.rotation.sin_cos();
    let (x, y) = (d.x * cos + d.y * sin, d.y * cos - d.x * sin);
    place_rows(table, &drafting()).iter().find_map(|placed| {
        let height = table.rows.get(placed.row)?.height;
        if y > placed.top || y < placed.top - height || x < placed.x {
            return None;
        }
        let mut right = placed.x;
        let column = table.widths.iter().position(|width| {
            right += width;
            x <= right
        })?;
        Some(first_of(table, (placed.row, column)))
    })
}

/// Validates `table` and writes what changed of it to the entity `id`.
fn store(ctx: &mut Context<'_>, id: ObjectId, table: &Table) -> Result<Changed> {
    table.validate(ctx.limits())?;
    let txn = ctx.txn()?;
    for (name, value) in table.stored() {
        txn.modify(id, FieldPath::new(name), Some(value))?;
    }
    ctx.set_selection(vec![id])?;
    Ok(Changed {
        objects: vec![IdParam(id)],
    })
}

fn positive(field: &str, size: Option<f64>) -> Result<Option<f64>> {
    match size {
        Some(v) if !v.is_finite() || v <= 0.0 => Err(invalid(field)),
        other => Ok(other),
    }
}

pub(crate) fn create(ctx: &mut Context<'_>, p: TableParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    check_finite("position", &p.position)?;
    check_finite("rotation", &[p.rotation])?;
    if p.columns == 0 || p.columns > MAX_COLUMNS {
        return Err(invalid("columns"));
    }
    if p.rows == 0 || p.rows > MAX_ROWS - 2 {
        return Err(invalid("rows"));
    }
    let width = positive("column_width", p.column_width)?;
    let height = positive("row_height", p.row_height)?;
    let style = used_style(&snapshot, TABLE_STYLE, p.style.as_deref())?;
    let format = style::Format::of(&snapshot, &style_values(&snapshot, TABLE_STYLE, style));
    let mut table = Table::from_values(&[]);
    let kinds = [(p.title, RowKind::Title), (p.header, RowKind::Header)];
    let kinds = kinds.iter().filter(|(on, _)| *on).map(|(_, kind)| *kind);
    let kinds = kinds.chain(std::iter::repeat_n(RowKind::Data, p.rows));
    table.rows = kinds
        .map(|kind| Row {
            kind,
            height: height
                .unwrap_or_else(|| line_height(format.heights[kind as usize], format.margin)),
        })
        .collect();
    let width = width.unwrap_or(COLUMN_HEIGHTS * format.heights[RowKind::Data as usize]);
    table.widths = vec![width; p.columns];
    if p.title && p.columns > 1 {
        table.merge((0, 0), (0, p.columns - 1))?;
    }
    for (row, texts) in p.cells.iter().enumerate() {
        for (column, text) in texts.iter().enumerate() {
            if row >= table.rows.len() || column >= table.widths.len() {
                return Err(invalid("cells"));
            }
            if first_of(&table, (row, column)) == (row, column) {
                table.set_cell(row, column, content(text));
            } else if !text.is_empty() {
                return Err(invalid("cells"));
            }
        }
    }
    table.validate(ctx.limits())?;
    let mut fields = vec![
        (
            field::POSITION,
            Value::Point2(Point2::new(p.position[0], p.position[1])),
        ),
        (field::ROTATION, Value::F64(p.rotation)),
    ];
    let indices = [field::COLUMNS, field::ROWS, field::CELLS, field::MERGES];
    let stored = table.stored().into_iter().map(|(_, value)| value);
    fields.extend(indices.into_iter().zip(stored));
    fields.extend(style.map(|id| (field::STYLE, Value::Reference(id))));
    let mut creator = Creator::new(&snapshot)?;
    creator.add(ctx, TABLE, fields)?;
    if let Some(name) = p.style {
        // A full settings store never fails the command.
        let _ = ctx.set_setting(CURRENT_STYLE, serde_json::json!(name));
    }
    Ok(creator.finish(ctx))
}

fn edit(ctx: &mut Context<'_>, p: TableEditParams) -> Result<Changed> {
    let snapshot = ctx.snapshot().clone();
    let id = p.object.0;
    let mut table = table_of(&snapshot, id)?;
    refuse_locked(&snapshot, &[id])?;
    if p.cells.is_empty() {
        return Err(invalid("cells"));
    }
    for c in &p.cells {
        let (row, column) = cell_at(&table, &c.cell)?;
        let new = match &c.block {
            Some(_) if !c.text.is_empty() => return Err(Error::new(codes::PARAMS_CONFLICT)),
            Some(name) => Some(Content::Block {
                block: Some(block_named(&snapshot, name)?),
                scale: positive("block_scale", c.block_scale)?.unwrap_or(1.0),
            }),
            None => content(&c.text),
        };
        table.set_cell(row, column, new);
    }
    store(ctx, id, &table)
}

fn modify(ctx: &mut Context<'_>, p: TableModifyParams) -> Result<Changed> {
    let snapshot = ctx.snapshot().clone();
    let id = p.object.0;
    let mut table = table_of(&snapshot, id)?;
    refuse_locked(&snapshot, &[id])?;
    let (row, column) = cell_at(&table, &p.cell)?;
    // A merged range is left as a whole: the next row is below it, the next column right of it.
    let (rows, columns) = table
        .merge_at(row, column)
        .map_or((1, 1), |m| (m.rows, m.columns));
    let size = positive("size", p.size)?;
    let height = table.rows.get(row).map_or(1.0, |r| r.height);
    let width = table.widths.get(column).copied().unwrap_or(1.0);
    let data = Row {
        kind: RowKind::Data,
        height,
    };
    let follow = |table: &mut Table, row, at, added| {
        formula::follow(table, formula::Shift { row, at, added })
    };
    match p.action {
        Action::RowAbove | Action::RowBelow => {
            let below = if p.action == Action::RowBelow {
                rows
            } else {
                0
            };
            table.insert_row(row + below, data)?;
            follow(&mut table, true, row + below, true)?;
        }
        Action::ColumnLeft | Action::ColumnRight => {
            let right = if p.action == Action::ColumnRight {
                columns
            } else {
                0
            };
            table.insert_column(column + right, width)?;
            follow(&mut table, false, column + right, true)?;
        }
        Action::DeleteRow => {
            table.delete_row(row)?;
            follow(&mut table, true, row, false)?;
        }
        Action::DeleteColumn => {
            table.delete_column(column)?;
            follow(&mut table, false, column, false)?;
        }
        Action::Merge => {
            let to = p.to.as_deref().ok_or_else(|| invalid("to"))?;
            let to = cell_at(&table, to).map_err(|_| invalid("to"))?;
            table.merge((row, column), to)?;
        }
        Action::Unmerge => {
            if !table.unmerge(row, column) {
                return Err(Error::new(codes::NOTHING_TO_CHANGE));
            }
        }
        Action::RowHeight => {
            let size = size.ok_or_else(|| invalid("size"))?;
            table
                .rows
                .iter_mut()
                .skip(row)
                .take(1)
                .for_each(|r| r.height = size);
        }
        Action::ColumnWidth => {
            let size = size.ok_or_else(|| invalid("size"))?;
            table
                .widths
                .iter_mut()
                .skip(column)
                .take(1)
                .for_each(|w| *w = size);
        }
    }
    store(ctx, id, &table)
}

fn create_next(state: &PromptState<'_>) -> Result<Step> {
    for (key, message, default) in [("columns", COLUMNS, 5), ("rows", ROWS, 4)] {
        if count_answer(state, key).is_none() {
            let default = arc_base::Quantity::new(f64::from(default), arc_base::Dimension::NONE);
            return Ok(Step::Ask(
                Prompt::new(key, message.message_id, count_accept())
                    .with_default(PromptInput::Number(default)),
            ));
        }
    }
    let mut style = remembered(state, CURRENT_STYLE, TABLE_STYLE);
    let (mut position, mut pending) = (None, false);
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("style", PromptInput::Text(name)) => (style, pending) = (Some(name.clone()), false),
            ("position", PromptInput::Keyword(_)) => pending = true,
            ("position", input) => position = point_of(state, input),
            _ => {}
        }
    }
    if pending {
        return Ok(Step::Ask(Prompt::new("style", STYLE.message_id, text(1))));
    }
    let Some(position) = position else {
        let words = [option("style", OPTION_STYLE, Some('s'))];
        return Ok(Step::Ask(
            Prompt::new("position", POSITION.message_id, point()).or(Accept::keywords(words)),
        ));
    };
    done(serde_json::json!({
        "columns": count_answer(state, "columns"), "rows": count_answer(state, "rows"),
        "position": [position.x, position.y], "style": style
    }))
}

fn create_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("style", PromptInput::Text(name)) => {
            used_style(state.snapshot, TABLE_STYLE, Some(name)).map(|_| ())
        }
        #[expect(clippy::cast_precision_loss, reason = "small limits")]
        ("columns", PromptInput::Number(n)) if n.value() > MAX_COLUMNS as f64 => {
            Err(invalid("columns"))
        }
        #[expect(clippy::cast_precision_loss, reason = "small limits")]
        ("rows", PromptInput::Number(n)) if n.value() > (MAX_ROWS - 2) as f64 => {
            Err(invalid("rows"))
        }
        _ => Ok(()),
    }
}

/// The table picked at the first prompt, or that prompt.
fn picked(state: &PromptState<'_>) -> Result<std::result::Result<(ObjectId, Table), Step>> {
    if let Some(PromptInput::Pick(id)) = state.answer("object") {
        return Ok(Ok((*id, table_of(state.snapshot, *id)?)));
    }
    let types = vec![TABLE.to_owned()];
    let prompt = Prompt::new("object", OBJECT.message_id, Accept::Pick { types });
    Ok(Err(Step::Ask(prompt)))
}

/// The name of the cell that `input` answers a cell prompt with: a point in it, or its name.
fn cell_told(state: &PromptState<'_>, table: &Table, input: &PromptInput) -> Option<String> {
    match input {
        PromptInput::Point(p) => {
            let (row, column) = cell_under(table, drawing_point(state.snapshot, *p))?;
            Some(cell_name(row, column))
        }
        PromptInput::Text(name) => {
            let (row, column) = cell_at(table, name).ok()?;
            Some(cell_name(row, column))
        }
        _ => None,
    }
}

fn cell_prompt(message: Message) -> Prompt {
    let words = [option("name", OPTION_NAME, Some('n'))];
    Prompt::new("cell", message.message_id, point()).or(Accept::keywords(words))
}

fn name_prompt() -> Prompt {
    Prompt::new("cell_name", CELL_NAME.message_id, text(1))
}

fn edit_next(state: &PromptState<'_>) -> Result<Step> {
    let (id, mut table) = match picked(state)? {
        Ok(picked) => picked,
        Err(ask) => return Ok(ask),
    };
    let mut cells: Vec<(String, String)> = Vec::new();
    let mut open: Option<String> = None;
    let mut named = false;
    let mut ended = false;
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("cell", PromptInput::Keyword(k)) if k == "end" => ended = true,
            ("cell", PromptInput::Keyword(_)) => named = true,
            ("cell" | "cell_name", input) => {
                (open, named) = (cell_told(state, &table, input), false)
            }
            ("content", PromptInput::Text(new)) => {
                if let Some(cell) = open.take() {
                    // A cell that is written twice offers what was typed first.
                    let (row, column) = cell_at(&table, &cell)?;
                    table.set_cell(row, column, content(new));
                    cells.push((cell, new.clone()));
                }
            }
            _ => {}
        }
    }
    if let Some(cell) = open {
        let old = typed(&table, cell_at(&table, &cell)?);
        return Ok(Step::Ask(
            Prompt::new("content", CONTENT.message_id, text(0))
                .with_default(PromptInput::Text(old)),
        ));
    }
    if named {
        return Ok(Step::Ask(name_prompt()));
    }
    if ended && !cells.is_empty() {
        let cells: Vec<_> = cells
            .into_iter()
            .map(|(cell, text)| serde_json::json!({"cell": cell, "text": text}))
            .collect();
        return done(serde_json::json!({"object": id.to_string(), "cells": cells}));
    }
    let mut prompt = cell_prompt(CELL);
    if !cells.is_empty() {
        let words = [
            option("name", OPTION_NAME, Some('n')),
            option("end", OPTION_END, Some('x')),
        ];
        prompt = Prompt::new("cell", CELL.message_id, point())
            .or(Accept::keywords(words))
            .with_default(PromptInput::Keyword("end".to_owned()));
    }
    Ok(Step::Ask(prompt))
}

fn modify_next(state: &PromptState<'_>) -> Result<Step> {
    let (id, table) = match picked(state)? {
        Ok(picked) => picked,
        Err(ask) => return Ok(ask),
    };
    let Some(action) = keyword_answer(state, "action") else {
        return Ok(Step::Ask(Prompt::new(
            "action",
            ACTION.message_id,
            Accept::keywords(action_options()),
        )));
    };
    let (mut told, mut named) = (Vec::new(), false);
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("cell", input) if keyword_of(input).is_some() => named = true,
            ("cell" | "cell_name", input) => {
                named = false;
                told.extend(cell_told(state, &table, input));
            }
            _ => {}
        }
    }
    if named {
        return Ok(Step::Ask(name_prompt()));
    }
    let Some(cell) = told.first() else {
        return Ok(Step::Ask(cell_prompt(CELL)));
    };
    let mut params = serde_json::json!({
        "object": id.to_string(), "action": action, "cell": cell
    });
    match action {
        "merge" => match told.get(1) {
            Some(to) => params["to"] = serde_json::json!(to),
            None => return Ok(Step::Ask(cell_prompt(OTHER_CELL))),
        },
        "row_height" | "column_width" => {
            let Some(PromptInput::Distance(meters)) = state.answer("size") else {
                let (row, column) = cell_at(&table, cell)?;
                let old = if action == "row_height" {
                    table.rows.get(row).map(|r| r.height)
                } else {
                    table.widths.get(column).copied()
                };
                let old = old.unwrap_or(1.0) * meters_per_unit(state.snapshot);
                return Ok(Step::Ask(
                    Prompt::new("size", SIZE.message_id, Accept::distance())
                        .with_default(PromptInput::Distance(old)),
                ));
            };
            params["size"] = serde_json::json!(from_meters(state.snapshot, *meters));
        }
        _ => {}
    }
    done(params)
}

fn action_options() -> [arc_command::KeywordOption; 10] {
    const ABOVE: Message = Message {
        message_id: "db-cmd-table-option-row-above",
    };
    const BELOW: Message = Message {
        message_id: "db-cmd-table-option-row-below",
    };
    const LEFT: Message = Message {
        message_id: "db-cmd-table-option-column-left",
    };
    const RIGHT: Message = Message {
        message_id: "db-cmd-table-option-column-right",
    };
    const DELETE_ROW: Message = Message {
        message_id: "db-cmd-table-option-delete-row",
    };
    const DELETE_COLUMN: Message = Message {
        message_id: "db-cmd-table-option-delete-column",
    };
    const MERGE: Message = Message {
        message_id: "db-cmd-table-option-merge",
    };
    const UNMERGE: Message = Message {
        message_id: "db-cmd-table-option-unmerge",
    };
    const HEIGHT: Message = Message {
        message_id: "db-cmd-table-option-row-height",
    };
    const WIDTH: Message = Message {
        message_id: "db-cmd-table-option-column-width",
    };
    [
        option("row_above", ABOVE, Some('a')),
        option("row_below", BELOW, Some('b')),
        option("column_left", LEFT, Some('l')),
        option("column_right", RIGHT, Some('r')),
        option("delete_row", DELETE_ROW, Some('d')),
        option("delete_column", DELETE_COLUMN, Some('e')),
        option("merge", MERGE, Some('m')),
        option("unmerge", UNMERGE, Some('u')),
        option("row_height", HEIGHT, Some('h')),
        option("column_width", WIDTH, Some('w')),
    ]
}

/// Refuses a point outside the table, the name of a cell it does not have and a size of zero.
fn cell_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("cell", PromptInput::Point(_)) | ("cell_name", PromptInput::Text(_)) => {
            let Ok((_, table)) = picked(state)? else {
                return Ok(());
            };
            cell_told(state, &table, input)
                .map(|_| ())
                .ok_or_else(|| Error::new(codes::PICK_INVALID))
        }
        ("size", PromptInput::Distance(d)) if *d <= 0.0 => Err(invalid("size")),
        _ => accept_all(state, prompt, input),
    }
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let check: CheckFn = cell_check;
    for command in [
        spec(
            "draftbuilder.table.create",
            CREATE_LABEL,
            CREATE_DESCRIPTION,
            create,
        )
        .with_prompt(machine(create_next, create_check)),
        spec(
            "draftbuilder.table.edit",
            EDIT_LABEL,
            EDIT_DESCRIPTION,
            edit,
        )
        .with_prompt(machine(edit_next, check)),
        spec(
            "draftbuilder.table.modify",
            MODIFY_LABEL,
            MODIFY_DESCRIPTION,
            modify,
        )
        .with_prompt(machine(modify_next, check)),
        style::spec(),
    ] {
        registry.register(command)?;
    }
    register_names(registry, Area::Table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_becomes_what_it_reads_as() {
        let text = |t: &str| {
            Some(Content::Text {
                text: t.to_owned(),
                fields: Vec::new(),
            })
        };
        assert_eq!(content(" "), None);
        assert_eq!(content("-1.50"), Some(Content::Number(-1.5)));
        assert_eq!(content("0"), Some(Content::Number(0.0)));
        assert_eq!(
            content("= A1+B2"),
            Some(Content::Formula("A1+B2".to_owned()))
        );
        for kept in ["007", "1e5", "inf", "1.2.3", "3 m", "A-1", "-"] {
            assert_eq!(content(kept), text(kept));
        }
        assert_eq!(content("'=x"), text("=x"));
        assert_eq!(content("'12"), text("12"));
    }
}
