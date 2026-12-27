//! Sheet sets (DB-PLOT-039, DB-PLOT-041, DB-PLOT-044): a text file that lists the sheets of a project, each
//! a layout of a drawing, with their numbers, titles, subsets and properties. The format is described in
//! `docs/architecture/sheet-set-format.md`.
//!
//! The commands read the file, change it and write it again as one step. Neither the drawings nor the open
//! drawing change, except by the list of the sheets, which is a table. PUBLISH takes a sheet set in place of
//! a drawing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use arc_base::{Error, Result};
use arc_command::{
    CommandSpec, Context, Permission, Prompt, PromptInput, PromptState, Registry, Roots, Step,
    UndoBehavior,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::draw::create::{Created, accept_all, done, machine, point_of};
use crate::error::{Message, codes};
use crate::modify::point;
use crate::publish::{self, DRAWINGS_KEY, FailedSheet, Sheets};
use crate::save::{check_target_writable, write_atomic};
use crate::text::text;
use crate::{links, script, table};

/// The identifier of the command NEWSHEETSET runs.
pub const CREATE: &str = "draftbuilder.sheet_set.create";
/// The identifier of the command SHEETSET runs.
pub const OPEN: &str = "draftbuilder.sheet_set.open";
/// The identifier of the command that changes a sheet set.
pub const EDIT: &str = "draftbuilder.sheet_set.edit";
/// The identifier of the command SHEETLIST runs.
pub const LIST: &str = "draftbuilder.sheet_set.table";

/// The extension of the files.
pub const EXTENSION: &str = "arcsheets";
const FORMAT: &str = "arc-sheet-set";
const VERSION: u32 = 1;
/// The most sheets of a set.
const MAX_SHEETS: usize = 1000;

/// A sheet of a set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sheet {
    /// The identifier of the sheet, which no other sheet of the set has and which never changes.
    pub id: u32,
    /// The number of the sheet, such as `A-101`.
    #[serde(default)]
    pub number: String,
    /// The title.
    #[serde(default)]
    pub title: String,
    /// The subset the sheet is in, with `/` between the names of nested ones; empty for none.
    #[serde(default)]
    pub subset: String,
    /// The drawing file, from the folder of the sheet set when it is not a whole path.
    pub drawing: String,
    /// The layout; null for the model space.
    #[serde(default)]
    pub layout: Option<String>,
    /// The properties of the sheet by their names.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// What a later version of the format added, kept as it is.
    #[serde(flatten)]
    #[schemars(skip)]
    other: Map<String, Value>,
}

/// A sheet set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SheetSet {
    format: String,
    version: u32,
    /// The name of the set.
    #[serde(default)]
    pub name: String,
    /// The properties of the project by their names.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// The sheets in their order.
    #[serde(default)]
    pub sheets: Vec<Sheet>,
    /// What a later version of the format added, kept as it is.
    #[serde(flatten)]
    #[schemars(skip)]
    other: Map<String, Value>,
}

impl SheetSet {
    fn new(name: String) -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            name,
            properties: BTreeMap::new(),
            sheets: Vec::new(),
            other: Map::new(),
        }
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        /// What says whether the rest can be read.
        #[derive(Deserialize)]
        struct Head {
            format: String,
            version: u32,
        }
        let invalid = || Error::new(codes::SHEET_SET_INVALID);
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let head: Head = serde_json::from_slice(bytes).map_err(|e| invalid().with_source(e))?;
        if head.format != FORMAT {
            return Err(invalid());
        }
        if head.version > VERSION {
            return Err(
                Error::new(codes::SHEET_SET_NEWER).with_arg("version", i64::from(head.version))
            );
        }
        let set: Self = serde_json::from_slice(bytes).map_err(|e| invalid().with_source(e))?;
        if set.sheets.len() > MAX_SHEETS {
            return Err(script::limit("sheets", MAX_SHEETS));
        }
        let ids: BTreeSet<u32> = set.sheets.iter().map(|s| s.id).collect();
        if ids.len() != set.sheets.len() {
            return Err(invalid());
        }
        Ok(set)
    }

    fn next_id(&self) -> Result<u32> {
        let last = self.sheets.iter().map(|s| s.id).max().unwrap_or(0);
        last.checked_add(1)
            .ok_or_else(|| Error::new(codes::SHEET_SET_INVALID))
    }

    /// The position of each of `ids`, in the order of the sheets.
    fn positions(&self, ids: &[u32]) -> Result<Vec<usize>> {
        let ids: BTreeSet<u32> = ids.iter().copied().collect();
        let found: Vec<usize> = (0..self.sheets.len())
            .filter(|at| ids.contains(&self.sheets[*at].id))
            .collect();
        if found.len() == ids.len() {
            Ok(found)
        } else {
            Err(Error::new(codes::SHEET_UNKNOWN))
        }
    }
}

/// Whether `path` names a sheet set.
pub(crate) fn is_set(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// The file of `sheet` in the set `path`.
#[must_use]
pub fn drawing_of(path: &Path, sheet: &Sheet) -> PathBuf {
    // Both separators are read on every system; written is the slash.
    let drawing = if cfg!(windows) {
        sheet.drawing.clone()
    } else {
        sheet.drawing.replace('\\', "/")
    };
    path.parent().unwrap_or(path).join(drawing)
}

/// Whether the set or subset `asked` holds a sheet of the subset `subset`.
fn is_in(subset: &str, asked: Option<&str>) -> bool {
    asked.is_none_or(|asked| {
        let rest = subset.strip_prefix(asked);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// The sheets of the set `path` for PUBLISH: the drawing, the layout and the name of each page.
pub(crate) fn pages(
    roots: &Roots,
    path: &Path,
    subset: Option<&str>,
) -> Result<Vec<(PathBuf, Option<String>, String)>> {
    let set = load(roots, path)?;
    let sheets = set.sheets.iter().filter(|s| is_in(&s.subset, subset));
    Ok(sheets
        .map(|sheet| {
            let name = format!("{} {}", sheet.number, sheet.title);
            let name = name.trim().to_owned();
            (drawing_of(path, sheet), sheet.layout.clone(), name)
        })
        .collect())
}

/// Reads the sheet set `path` through the read roots.
///
/// # Errors
/// The errors of the read, `db.cmd.sheet_set_invalid` for a file that is not a sheet set,
/// `db.cmd.sheet_set_newer` for one of a later version, and `db.cmd.script_limit` for one that is too large.
pub fn load(roots: &Roots, path: &Path) -> Result<SheetSet> {
    SheetSet::parse(&script::read_bytes(roots, path)?)
}

fn store(ctx: &Context<'_>, path: &Path, set: &SheetSet) -> Result<Vec<String>> {
    let mut text = serde_json::to_string_pretty(set)
        .map_err(|e| Error::new(codes::SHEET_SET_INVALID).with_source(e))?;
    text.push('\n');
    write_atomic(ctx.session(), path, text.as_bytes())
}

/// What is known of the sheet set that was made or opened last in this process: the panel shows it and
/// SHEETLIST lists it.
static CURRENT: Mutex<Option<Arc<SheetSetResult>>> = Mutex::new(None);

/// The sheet set that was made or opened last in this process, as the commands here read or wrote it last.
/// Another value after each of them.
#[must_use]
pub fn current() -> Option<Arc<SheetSetResult>> {
    CURRENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Makes `now` the current set.
fn make_current(now: SheetSetResult) -> SheetSetResult {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    *current = Some(Arc::new(now.clone()));
    now
}

/// Parameters of `draftbuilder.sheet_set.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    /// The `.arcsheets` file to write, inside the session's write roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The name of the set; the name of the file when absent.
    #[serde(default)]
    #[schemars(length(max = 255))]
    pub name: Option<String>,
    /// The drawings whose layouts are the first sheets.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub sheets: Vec<Sheets>,
}

/// Parameters of `draftbuilder.sheet_set.open`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenParams {
    /// The `.arcsheets` file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
}

/// What `draftbuilder.sheet_set.edit` does.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SheetSetOperation {
    /// Adds the layouts of drawings as sheets at the end.
    Add {
        /// The drawings.
        #[schemars(length(min = 1, max = 1000))]
        sheets: Vec<Sheets>,
        /// The subset the sheets are put in.
        #[serde(default)]
        #[schemars(length(max = 1024))]
        subset: String,
    },
    /// Changes sheets. What is absent stays.
    Change {
        /// The identifiers of the sheets.
        #[schemars(length(min = 1, max = 1000))]
        ids: Vec<u32>,
        /// The new number.
        #[serde(default)]
        #[schemars(length(max = 255))]
        number: Option<String>,
        /// The new title.
        #[serde(default)]
        #[schemars(length(max = 1024))]
        title: Option<String>,
        /// The new subset; empty for none.
        #[serde(default)]
        #[schemars(length(max = 1024))]
        subset: Option<String>,
        /// The properties to set; an empty value removes one.
        #[serde(default)]
        properties: BTreeMap<String, String>,
    },
    /// Numbers sheets in their order: the prefix and a number that counts up.
    Number {
        /// The identifiers of the sheets; all sheets when absent.
        #[serde(default)]
        #[schemars(length(max = 1000))]
        ids: Vec<u32>,
        /// What is before the number, such as `A-`.
        #[serde(default)]
        #[schemars(length(max = 255))]
        prefix: String,
        /// The first number.
        #[serde(default = "one")]
        first: u32,
        /// The digits of each number, filled up with zeros.
        #[serde(default)]
        #[schemars(range(max = 9))]
        digits: u8,
    },
    /// Moves sheets, which keep their order, before another one.
    Move {
        /// The identifiers of the sheets.
        #[schemars(length(min = 1, max = 1000))]
        ids: Vec<u32>,
        /// The sheet they are put before; the end of the set when absent.
        #[serde(default)]
        before: Option<u32>,
    },
    /// Takes sheets out of the set. Their drawings stay as they are.
    Remove {
        /// The identifiers of the sheets.
        #[schemars(length(min = 1, max = 1000))]
        ids: Vec<u32>,
    },
    /// Changes the set itself.
    Set {
        /// The new name.
        #[serde(default)]
        #[schemars(length(max = 255))]
        name: Option<String>,
        /// The properties to set; an empty value removes one.
        #[serde(default)]
        properties: BTreeMap<String, String>,
    },
}

fn one() -> u32 {
    1
}

/// Parameters of `draftbuilder.sheet_set.edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditParams {
    /// The `.arcsheets` file, inside the session's read and write roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// What to do.
    pub operation: SheetSetOperation,
}

/// The result of the commands that read or change a sheet set.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SheetSetResult {
    /// The file.
    pub path: String,
    /// The set.
    pub set: SheetSet,
    /// The identifiers of the sheets whose drawing is not found or may not be read.
    pub missing: Vec<u32>,
    /// The drawings that gave no sheet.
    pub failed: Vec<FailedSheet>,
    /// Problems that did not stop the command.
    pub warnings: Vec<String>,
}

/// A column of the list of sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    /// The number.
    Number,
    /// The title.
    Title,
    /// The subset.
    Subset,
    /// The name of the drawing file.
    Drawing,
    /// The layout.
    Layout,
}

/// Parameters of `draftbuilder.sheet_set.table`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The `.arcsheets` file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The top left corner, in drawing units.
    pub position: [f64; 2],
    /// The columns; the number and the title when absent.
    #[serde(default = "columns")]
    #[schemars(length(min = 1, max = 5))]
    pub columns: Vec<Column>,
    /// The texts of the header row; no header row when absent.
    #[serde(default)]
    #[schemars(length(max = 5), inner(length(max = 255)))]
    pub header: Vec<String>,
}

fn columns() -> Vec<Column> {
    vec![Column::Number, Column::Title]
}

/// Adds the layouts of the drawings `asked` to the end of `set`, whose file is `path`.
fn add(
    ctx: &mut Context<'_>,
    path: &Path,
    set: &mut SheetSet,
    asked: Vec<Sheets>,
    subset: &str,
) -> Result<Vec<FailedSheet>> {
    let (found, failed) = publish::layouts(ctx, asked)?;
    if set.sheets.len() + found.len() > MAX_SHEETS {
        return Err(script::limit("sheets", MAX_SHEETS));
    }
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let folder = whole.parent().unwrap_or(&whole);
    let mut id = set.next_id()?;
    let mut of_drawing: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for (drawing, _) in &found {
        *of_drawing.entry(drawing.clone()).or_default() += 1;
    }
    for (drawing, layout) in found {
        let name = drawing.file_stem().unwrap_or_default().to_string_lossy();
        let title = match &layout {
            Some(layout) if of_drawing.get(&drawing).is_some_and(|n| *n > 1) => {
                format!("{name} - {layout}")
            }
            _ => name.into_owned(),
        };
        let file = std::path::absolute(&drawing).unwrap_or(drawing);
        let relative = links::relative(folder, &file).map(|path| path.replace('\\', "/"));
        set.sheets.push(Sheet {
            id,
            number: (set.sheets.len() + 1).to_string(),
            title,
            subset: subset.to_owned(),
            drawing: relative.unwrap_or_else(|| file.to_string_lossy().into_owned()),
            layout,
            properties: BTreeMap::new(),
            other: Map::new(),
        });
        id = id
            .checked_add(1)
            .ok_or_else(|| Error::new(codes::SHEET_SET_INVALID))?;
    }
    Ok(failed)
}

fn result(
    ctx: &Context<'_>,
    path: String,
    set: SheetSet,
    failed: Vec<FailedSheet>,
    warnings: Vec<String>,
) -> SheetSetResult {
    let file = PathBuf::from(&path);
    // Several sheets are often of one drawing.
    let mut found: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let missing = set.sheets.iter().filter(|sheet| {
        let drawing = drawing_of(&file, sheet);
        let roots = &ctx.session().roots;
        !*found
            .entry(drawing)
            .or_insert_with_key(|d| roots.open_read(d).is_ok())
    });
    let missing = missing.map(|sheet| sheet.id).collect();
    SheetSetResult {
        path,
        set,
        missing,
        failed,
        warnings,
    }
}

/// A path of a sheet set.
fn checked(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path);
    if is_set(&path) {
        Ok(path)
    } else {
        Err(Error::new(codes::SHEET_SET_INVALID))
    }
}

fn create(ctx: &mut Context<'_>, p: CreateParams) -> Result<SheetSetResult> {
    let path = checked(&p.path)?;
    check_target_writable(ctx.session(), &path)?;
    let stem = || {
        let stem = path.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    };
    let mut set = SheetSet::new(p.name.unwrap_or_else(stem));
    let failed = add(ctx, &path, &mut set, p.sheets, "")?;
    ctx.checkpoint()?;
    let warnings = store(ctx, &path, &set)?;
    Ok(make_current(result(ctx, p.path, set, failed, warnings)))
}

fn open(ctx: &mut Context<'_>, p: OpenParams) -> Result<SheetSetResult> {
    let path = checked(&p.path)?;
    let set = load(&ctx.session().roots, &path)?;
    let opened = result(ctx, p.path, set, Vec::new(), Vec::new());
    Ok(make_current(opened))
}

/// Sets `values` in `properties`; an empty value removes one.
fn set_properties(properties: &mut BTreeMap<String, String>, values: &BTreeMap<String, String>) {
    for (name, value) in values {
        if value.is_empty() {
            properties.remove(name);
        } else {
            properties.insert(name.clone(), value.clone());
        }
    }
}

fn change(set: &mut SheetSet, operation: SheetSetOperation) -> Result<()> {
    match operation {
        // Needs the drawings: see `edit`.
        SheetSetOperation::Add { .. } => {}
        SheetSetOperation::Change {
            ids,
            number,
            title,
            subset,
            properties,
        } => {
            for at in set.positions(&ids)? {
                let sheet = &mut set.sheets[at];
                let fields = [
                    (&mut sheet.number, &number),
                    (&mut sheet.title, &title),
                    (&mut sheet.subset, &subset),
                ];
                for (field, new) in fields {
                    if let Some(new) = new {
                        field.clone_from(new);
                    }
                }
                set_properties(&mut sheet.properties, &properties);
            }
        }
        SheetSetOperation::Number {
            ids,
            prefix,
            first,
            digits,
        } => {
            let at = if ids.is_empty() {
                (0..set.sheets.len()).collect()
            } else {
                set.positions(&ids)?
            };
            let width = usize::from(digits.min(9));
            for (number, at) in (u64::from(first)..).zip(at) {
                set.sheets[at].number = format!("{prefix}{number:0width$}");
            }
        }
        SheetSetOperation::Move { ids, before } => {
            set.positions(&ids)?;
            let before = before.filter(|id| !ids.contains(id));
            if let Some(before) = before {
                set.positions(&[before])?;
            }
            let (moved, mut rest): (Vec<_>, Vec<_>) = std::mem::take(&mut set.sheets)
                .into_iter()
                .partition(|sheet| ids.contains(&sheet.id));
            let at = rest.iter().position(|sheet| Some(sheet.id) == before);
            let at = at.unwrap_or(rest.len());
            rest.splice(at..at, moved);
            set.sheets = rest;
        }
        SheetSetOperation::Remove { ids } => {
            set.positions(&ids)?;
            set.sheets.retain(|sheet| !ids.contains(&sheet.id));
        }
        SheetSetOperation::Set { name, properties } => {
            if let Some(name) = name {
                set.name = name;
            }
            set_properties(&mut set.properties, &properties);
        }
    }
    Ok(())
}

fn edit(ctx: &mut Context<'_>, p: EditParams) -> Result<SheetSetResult> {
    let path = checked(&p.path)?;
    check_target_writable(ctx.session(), &path)?;
    let mut set = load(&ctx.session().roots, &path)?;
    let mut failed = Vec::new();
    if let SheetSetOperation::Add { sheets, subset } = p.operation {
        failed = add(ctx, &path, &mut set, sheets, &subset)?;
    } else {
        change(&mut set, p.operation)?;
    }
    ctx.checkpoint()?;
    let warnings = store(ctx, &path, &set)?;
    let changed = result(ctx, p.path, set, failed, warnings);
    if current().is_some_and(|current| Path::new(&current.path) == path) {
        return Ok(make_current(changed));
    }
    Ok(changed)
}

fn list(ctx: &mut Context<'_>, p: ListParams) -> Result<Created> {
    let path = checked(&p.path)?;
    let set = load(&ctx.session().roots, &path)?;
    if set.sheets.is_empty() {
        return Err(Error::new(codes::SHEET_SET_EMPTY));
    }
    let row = |sheet: &Sheet| {
        let cell = |column: &Column| match column {
            Column::Number => sheet.number.clone(),
            Column::Title => sheet.title.clone(),
            Column::Subset => sheet.subset.clone(),
            Column::Drawing => drawing_of(&path, sheet)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Column::Layout => sheet.layout.clone().unwrap_or_default(),
        };
        p.columns.iter().map(cell).collect::<Vec<_>>()
    };
    let title = vec![set.name.clone()];
    let mut cells = Vec::new();
    if !set.name.is_empty() {
        cells.push(title);
    }
    if !p.header.is_empty() {
        cells.push(p.header.clone());
    }
    cells.extend(set.sheets.iter().map(row));
    table::create(
        ctx,
        table::TableParams {
            position: p.position,
            columns: p.columns.len(),
            rows: set.sheets.len(),
            title: !set.name.is_empty(),
            header: !p.header.is_empty(),
            cells,
            column_width: None,
            row_height: None,
            rotation: 0.0,
            style: None,
        },
    )
}

const CREATE_LABEL: Message = Message {
    message_id: "db-cmd-sheet-set-create-label",
};
const CREATE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-sheet-set-create-description",
};
const OPEN_LABEL: Message = Message {
    message_id: "db-cmd-sheet-set-open-label",
};
const OPEN_DESCRIPTION: Message = Message {
    message_id: "db-cmd-sheet-set-open-description",
};
const EDIT_LABEL: Message = Message {
    message_id: "db-cmd-sheet-set-edit-label",
};
const EDIT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-sheet-set-edit-description",
};
const LIST_LABEL: Message = Message {
    message_id: "db-cmd-sheet-set-table-label",
};
const LIST_DESCRIPTION: Message = Message {
    message_id: "db-cmd-sheet-set-table-description",
};
const DRAWINGS: Message = Message {
    message_id: "db-cmd-sheet-set-drawings",
};
const NEW_PATH: Message = Message {
    message_id: "db-cmd-sheet-set-new-path",
};
const PATH: Message = Message {
    message_id: "db-cmd-sheet-set-path",
};
const POSITION: Message = Message {
    message_id: "db-cmd-sheet-set-position",
};

fn ask(key: &str, message: &Message) -> Step {
    Step::Ask(Prompt::new(key, message.message_id, text(1)))
}

fn create_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(drawings)) = state.answer(DRAWINGS_KEY) else {
        return Ok(ask(DRAWINGS_KEY, &DRAWINGS));
    };
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(ask("path", &NEW_PATH));
    };
    let sheets: Vec<_> = publish::split(drawings)
        .map(|drawing| json!({"drawing": drawing}))
        .collect();
    done(json!({"path": path, "sheets": sheets}))
}

fn open_next(state: &PromptState<'_>) -> Result<Step> {
    match state.answer("path") {
        Some(PromptInput::Text(path)) => done(json!({"path": path})),
        _ => Ok(ask("path", &PATH)),
    }
}

fn list_next(state: &PromptState<'_>) -> Result<Step> {
    let path = match state.answer("path") {
        Some(PromptInput::Text(path)) => path.clone(),
        _ => match current() {
            Some(current) => current.path.clone(),
            None => return Ok(ask("path", &PATH)),
        },
    };
    match state
        .answer("position")
        .and_then(|input| point_of(state, input))
    {
        Some(at) => done(json!({"path": path, "position": [at.x, at.y]})),
        None => Ok(Step::Ask(Prompt::new(
            "position",
            POSITION.message_id,
            point(),
        ))),
    }
}

/// Registers the commands of sheet sets.
///
/// # Errors
/// `cmd.duplicate` when an identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    let files = [
        Permission::Read,
        Permission::FileRead,
        Permission::FileWrite,
    ];
    registry.register(
        CommandSpec::new(
            CREATE,
            CREATE_LABEL.message_id,
            CREATE_DESCRIPTION.message_id,
            create,
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions(files)
        .with_prompt(machine(create_next, accept_all)),
    )?;
    registry.register(
        CommandSpec::new(
            OPEN,
            OPEN_LABEL.message_id,
            OPEN_DESCRIPTION.message_id,
            open,
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read, Permission::FileRead])
        .with_prompt(machine(open_next, accept_all)),
    )?;
    registry.register(
        CommandSpec::new(
            EDIT,
            EDIT_LABEL.message_id,
            EDIT_DESCRIPTION.message_id,
            edit,
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions(files),
    )?;
    registry.register(
        CommandSpec::new(
            LIST,
            LIST_LABEL.message_id,
            LIST_DESCRIPTION.message_id,
            list,
        )
        .with_permissions([Permission::Read, Permission::Edit, Permission::FileRead])
        .with_prompt(machine(list_next, accept_all)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_what_a_later_program_added_and_refuses_what_it_cannot_read() {
        let text = r#"{"format": "arc-sheet-set", "version": 1, "name": "P", "issues": [1],
            "sheets": [{"id": 4, "drawing": "a.dxf", "revision": "B"}]}"#;
        let set = SheetSet::parse(text.as_bytes()).unwrap();
        assert_eq!(set.next_id().unwrap(), 5);
        let written = serde_json::to_value(&set).unwrap();
        assert_eq!(written["issues"], json!([1]));
        assert_eq!(written["sheets"][0]["revision"], "B");
        for (text, code) in [
            ("[]", "db.cmd.sheet_set_invalid"),
            (
                r#"{"format": "x", "version": 1}"#,
                "db.cmd.sheet_set_invalid",
            ),
            (
                r#"{"format": "arc-sheet-set", "version": 2, "sheets": 1}"#,
                "db.cmd.sheet_set_newer",
            ),
            (
                r#"{"format": "arc-sheet-set", "version": 1, "sheets":
                    [{"id": 1, "drawing": "a"}, {"id": 1, "drawing": "b"}]}"#,
                "db.cmd.sheet_set_invalid",
            ),
        ] {
            let error = SheetSet::parse(text.as_bytes()).unwrap_err();
            assert_eq!(error.code(), code, "{text}");
        }
    }

    #[test]
    fn a_subset_holds_the_nested_ones() {
        assert!(is_in("Plans", None) && is_in("Plans/Ground", Some("Plans")));
        assert!(!is_in("Plans 2", Some("Plans")) && !is_in("", Some("Plans")));
    }
}
