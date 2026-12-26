//! Blocks and files. INSERTFILE (`draftbuilder.block.insert_file`) makes a block of the model space of a
//! drawing file and places references of it. WBLOCK (`draftbuilder.block.write`) writes a block, objects or
//! the whole drawing to a file of its own.
//!
//! The base point of the block is the insertion base point of the file (`$INSBASE`), and the attribute
//! definitions of the block are those in the model space of the file.

use std::path::Path;

use arc_base::{Error, ObjectId, Result};
use arc_command::{
    Accept, CommandSpec, Context, IdParam, Permission, Prompt, PromptInput, PromptState, Step,
    UndoBehavior,
};
use arc_doc::Snapshot;
use arc_draft::types::SpaceUnit;
use arc_draft_dxf::commands::DxfVersion;
use arc_io_dxf::model::{Block, BlockBegin, HeaderVariable, Insert, SeqEnd};
use arc_io_dxf::{Drawing, Entity, EntityKind, Group, Value};
use draftbuilder_io::report::merge;
use draftbuilder_io::save::{Request, export};
use draftbuilder_model::database::Database;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::attribute::{Placement, unit_of};
use super::insert::{BlockInsertParams, place, placement};
use super::{NAME_PROMPT, block_named, point_accept};
use crate::clipboard::{Clip, clip_of};
use crate::draw::create::{accept_all, done, keyword_of, machine, option, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::{entity_selection, erase_entities, selection_answer};
use crate::open::{create_model_space, detect, fresh_fingerprint, open_output, read_drawing};
use crate::save::{check_target, check_target_writable, encode, set_header, write_atomic};
use crate::scratch::scratch;
use crate::select::candidates::entities_of;
use crate::settings::header::header_values;
use crate::text::style::check_name;
use crate::text::{invalid, text};
use crate::transplant::{transplant, transplant_block};

/// The identifier of the command INSERTFILE runs.
pub const INSERT_FILE: &str = "draftbuilder.block.insert_file";
/// The identifier of the command WBLOCK runs.
pub const WRITE: &str = "draftbuilder.block.write";

/// The header variable with the insertion base point.
const BASE_VARIABLE: &str = "$INSBASE";
/// The header variables a written part of a drawing takes from it: those that change how it looks and how
/// its lengths and angles read.
const KEPT_VARIABLES: [&str; 7] = [
    "$LTSCALE", "$LUNITS", "$LUPREC", "$AUNITS", "$AUPREC", "$PDMODE", "$PDSIZE",
];

/// Parameters of `draftbuilder.block.insert_file`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertFileParams {
    /// The DWG or DXF file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The name of the block; the name of the file without its extension when absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub name: Option<String>,
    /// The insertion points in drawing units, one reference each.
    #[schemars(length(min = 1, max = 10000))]
    pub points: Vec<[f64; 2]>,
    /// The scale along the axes of the block, not zero; a negative one mirrors. 1 when absent.
    #[serde(default)]
    pub scale: Option<[f64; 2]>,
    /// The rotation in radians; 0 when absent.
    #[serde(default)]
    pub rotation: Option<f64>,
    /// Attribute values by tag; the others take the default of the block.
    #[serde(default)]
    pub attributes: std::collections::BTreeMap<String, String>,
    /// Whether a block with the name gets the content of the file. When absent the block of the drawing is
    /// used and the file is not read.
    #[serde(default)]
    pub redefine: bool,
}

/// The result of `draftbuilder.block.insert_file`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertFileResult {
    /// The name of the block.
    pub name: String,
    /// The references.
    pub ids: Vec<IdParam>,
    /// Whether the file was read; not when the drawing had the block.
    pub read: bool,
    /// The number of objects in the block.
    pub objects: usize,
    /// The names of layers, styles and blocks that differ in the file and the drawing; the block uses those
    /// of the drawing.
    pub kept: Vec<String>,
    /// The loss report of the reading; null when the file was not read.
    pub report: serde_json::Value,
}

/// Parameters of `draftbuilder.block.write`. Without `block` and `objects` the whole drawing is written.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockWriteParams {
    /// The file to write, inside the session's write roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The name of the block whose content is written.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub block: Option<String>,
    /// The entities of the current space that are written.
    #[serde(default)]
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Option<Vec<IdParam>>,
    /// The insertion base point of the file for `objects`, in drawing units; the origin when absent.
    #[serde(default)]
    pub base: Option<[f64; 2]>,
    /// The version to write; the default is the newest.
    #[serde(default)]
    pub version: DxfVersion,
    /// Whether to write the binary form instead of ASCII.
    #[serde(default)]
    pub binary: bool,
}

/// The result of `draftbuilder.block.write`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BlockWriteResult {
    /// The file.
    pub path: String,
    /// The bytes written.
    pub bytes: u64,
    /// The entities written, in the space and in blocks.
    pub entities: u64,
    /// The loss report of the writing.
    pub report: serde_json::Value,
    /// Warnings about a file that is in place, as those of `draftbuilder.drawing.save`.
    pub warnings: Vec<String>,
}

const INSERT_LABEL: Message = Message {
    message_id: "db-cmd-block-insert-file-label",
};
const INSERT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-insert-file-description",
};
const INSERT_PATH: Message = Message {
    message_id: "db-cmd-block-insert-file-path",
};
const OPTION_NAME: Message = Message {
    message_id: "db-cmd-block-option-name",
};
const WRITE_LABEL: Message = Message {
    message_id: "db-cmd-block-write-label",
};
const WRITE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-write-description",
};
const WRITE_PATH: Message = Message {
    message_id: "db-cmd-block-write-path",
};
const WRITE_SOURCE: Message = Message {
    message_id: "db-cmd-block-write-source",
};
const OPTION_OBJECTS: Message = Message {
    message_id: "db-cmd-block-option-objects",
};
const OPTION_DRAWING: Message = Message {
    message_id: "db-cmd-block-option-drawing",
};
const BASE: Message = Message {
    message_id: "db-cmd-block-base",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-modify-objects",
};

fn is_named(block: &Block, name: &str) -> bool {
    matches!(&block.begin.kind, EntityKind::Block(begin) if crate::fold::fold(&begin.name) == crate::fold::fold(name))
}

/// Makes the model space of a drawing that was read its block `name`.
fn space_to_block(drawing: &mut Drawing, name: &str) -> Result<()> {
    if drawing.blocks.iter().any(|block| is_named(block, name)) {
        return Err(Error::new(codes::BLOCK_IN_FILE).with_detail("name", name));
    }
    let base = drawing.header_variable(BASE_VARIABLE).unwrap_or_default();
    let at = |code| {
        base.iter()
            .find_map(|g| match g.value {
                Value::Double(value) if g.code == code => Some(value),
                _ => None,
            })
            .unwrap_or_default()
    };
    let begin = BlockBegin {
        name: name.to_owned(),
        base: [at(10), at(20), 0.0],
        ..BlockBegin::default()
    };
    let mut entities = std::mem::take(&mut drawing.entities);
    entities.retain(|entity| !entity.props.paper_space);
    drawing.blocks.push(Block {
        begin: Entity::new(EntityKind::Block(begin)),
        entities,
        end: Entity::new(EntityKind::BlockEnd(SeqEnd::default())),
    });
    Ok(())
}

/// The name of the block that holds the content of a drawing whose base point is not the origin.
const MOVED: &str = "ARC-BASE";

/// Makes a drawing that was read ready to be placed in another: the content of the block `block`, or, with
/// `None`, a model space whose origin is the insertion base point.
pub(crate) fn prepare(drawing: &mut Drawing, block: Option<&str>) -> Result<()> {
    if let Some(name) = block {
        return space_to_block(drawing, name);
    }
    let base = drawing.header_variable(BASE_VARIABLE).unwrap_or_default();
    let moved = |g: &Group| {
        matches!(g.code, 10 | 20) && matches!(g.value, Value::Double(value) if value != 0.0)
    };
    if base.iter().any(moved) {
        space_to_block(drawing, MOVED)?;
        let insert = Insert {
            block: MOVED.to_owned(),
            ..Insert::default()
        };
        drawing.entities = vec![Entity::new(EntityKind::Insert(insert))];
    }
    Ok(())
}

/// Moves the content of the block `name` of an exported drawing to its model space.
fn block_to_space(drawing: &mut Drawing, name: &str) {
    let Some(index) = drawing.blocks.iter().position(|b| is_named(b, name)) else {
        return;
    };
    let block = drawing.blocks.remove(index);
    let mut owner = None;
    if let Some(records) = drawing.tables.block_records.as_mut() {
        let fold = crate::fold::fold;
        records.entries.retain(|r| fold(&r.name) != fold(name));
        let space = |name: &str| name.eq_ignore_ascii_case("*Model_Space");
        let space = records.entries.iter().find(|r| space(&r.name));
        owner = space.and_then(|r| r.head.handle);
    }
    drawing
        .entities
        .extend(block.entities.into_iter().map(|mut entity| {
            entity.head.owner = owner;
            entity
        }));
}

/// The name of the block of the file at `path`.
pub(super) fn name_of_file(path: &str) -> String {
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str());
    stem.unwrap_or_default().trim().to_owned()
}

fn insert_file(ctx: &mut Context<'_>, p: InsertFileParams) -> Result<InsertFileResult> {
    let name = p.name.unwrap_or_else(|| name_of_file(&p.path));
    check_name(&name)?;
    let snapshot = ctx.snapshot().clone();
    let own = block_named(&snapshot, &name).ok();
    let read = own.is_none() || p.redefine;
    let (mut kept, mut report) = (Vec::new(), serde_json::Value::Null);
    if read {
        let path = Path::new(&p.path);
        let format = detect(ctx, path)?;
        let mut output = read_drawing(ctx, path, format)?;
        space_to_block(&mut output.drawing, &name)?;
        let (source, opened) = scratch(ctx.session(), move |ctx| {
            open_output(ctx, output, format, None)
        })?;
        let links = crate::links::homed(&source);
        crate::links::home(&links, Some(path), ctx.session(), false);
        report = opened.report;
        if let Some(own) = own {
            erase_entities(ctx, &entities_of(&snapshot, own))?;
        }
        let made = transplant_block(ctx, &source, block_named(&source, &name)?, own)?;
        kept = made.kept.into_iter().collect();
    }
    let snapshot = ctx.txn()?.snapshot().clone();
    let params = BlockInsertParams {
        name,
        points: p.points,
        scale: p.scale,
        rotation: p.rotation,
        attributes: p.attributes,
    };
    let placed = place(ctx, &snapshot, &params)?;
    Ok(InsertFileResult {
        ids: placed.ids,
        read,
        objects: entities_of(&snapshot, block_named(&snapshot, &params.name)?).len(),
        name: params.name,
        kept,
        report,
    })
}

/// A drawing with only the part that is written: the entities of `clip` in its model space, or its block
/// `block`.
fn part(
    ctx: &mut Context<'_>,
    clip: Clip,
    block: Option<ObjectId>,
) -> Result<(Snapshot, ObjectId)> {
    scratch(ctx.session(), move |ctx| {
        let space = create_model_space(ctx, clip.unit)?;
        match block {
            Some(block) => transplant_block(ctx, &clip.source, block, None)?,
            None => transplant(ctx, &clip.source, &clip.ids, space, None)?,
        };
        crate::layer::ensure_layer_zero(ctx)?;
        Ok(space)
    })
}

/// What the parameters of a write name: a part of the drawing, and the block when it is one. `None` for
/// the whole drawing.
fn part_of(ctx: &Context<'_>, p: &BlockWriteParams) -> Result<Option<(Clip, Option<ObjectId>)>> {
    let source = ctx.snapshot();
    match (&p.block, &p.objects) {
        (Some(_), Some(_)) => Err(invalid("objects")),
        (_, None) if p.base.is_some() => Err(invalid("base")),
        (None, None) => Ok(None),
        (None, Some(objects)) => {
            let clip = clip_of(ctx, objects, Some(p.base.unwrap_or_default()))?;
            Ok(Some((clip, None)))
        }
        (Some(name), None) => {
            let block = block_named(source, name)?;
            let unit = match (unit_of(source, block)?, crate::model_space(source)) {
                // A block without a unit is in that of the drawing.
                (SpaceUnit::Unitless, Some(space)) => unit_of(source, space)?,
                (unit, _) => unit,
            };
            let clip = Clip {
                base: Placement::base_of(source, block)?,
                unit,
                ids: Vec::new(),
                source: source.clone(),
            };
            Ok(Some((clip, Some(block))))
        }
    }
}

fn write(ctx: &mut Context<'_>, p: BlockWriteParams) -> Result<BlockWriteResult> {
    let path = Path::new(&p.path);
    check_target(&p.path)?;
    check_target_writable(ctx.session(), path)?;
    let source = ctx.snapshot().clone();
    let mut header = header_values(&source);
    let mut base = [0.0; 2];
    let (drawing, space) = if let Some((clip, block)) = part_of(ctx, &p)? {
        header.retain(|v| KEPT_VARIABLES.contains(&v.name.as_str()));
        base = clip.base;
        part(ctx, clip, block)?
    } else {
        let space = crate::model_space(&source);
        let space = space.ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
        (source.clone(), space)
    };
    header.push(HeaderVariable {
        name: BASE_VARIABLE.to_owned(),
        values: [(10, base[0]), (20, base[1]), (30, 0.0)]
            .map(|(code, value)| Group::double(code, value))
            .to_vec(),
    });
    let request = Request {
        fingerprint: fresh_fingerprint(ctx)?,
        fingerprint_assigned: true,
        version_guid: fresh_fingerprint(ctx)?,
        floor: Database::of(&drawing).top(),
        annotation_scale: crate::annotation::stored(&source),
    };
    let mut exported = export(&drawing, space, &request)?;
    crate::links::write_paths(&drawing, &mut exported.drawing, path);
    if let Some(name) = &p.block {
        block_to_space(&mut exported.drawing, name);
    }
    for variable in header {
        set_header(&mut exported.drawing, variable);
    }
    let output = encode(ctx, &exported, p.version, p.binary)?;
    let warnings = write_atomic(ctx.session(), path, &output.bytes)?;
    let mut report = exported.report;
    merge(&mut report, &output.report);
    Ok(BlockWriteResult {
        bytes: u64::try_from(output.bytes.len()).unwrap_or(u64::MAX),
        entities: exported.entities,
        report: serde_json::to_value(&report)
            .map_err(|_| Error::new(arc_command::error::codes::RESULT_INVALID))?,
        warnings,
        path: p.path,
    })
}

fn insert_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(Step::Ask(Prompt::new(
            "path",
            INSERT_PATH.message_id,
            text(1),
        )));
    };
    let mut name = name_of_file(path);
    // The answer to the question holds for the name asked about.
    let mut redefine = None;
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("name", PromptInput::Text(given)) => (name, redefine) = (given.clone(), None),
            ("redefine", input) => redefine = Some(keyword_of(input) == Some("yes")),
            _ => {}
        }
    }
    let naming = |a: &arc_command::Answer| keyword_of(&a.input) == Some("name");
    if state.answers.last().is_some_and(naming) {
        return Ok(Step::Ask(Prompt::new(
            "name",
            NAME_PROMPT.message_id,
            text(1),
        )));
    }
    if redefine.is_none() && block_named(state.snapshot, &name).is_ok() {
        return Ok(Step::Ask(super::redefine_prompt()));
    }
    match placement(state, vec![option("name", OPTION_NAME, Some('n'))]) {
        Ok(given) => given.with(serde_json::json!({
            "path": path, "name": name, "redefine": redefine.unwrap_or(false)
        })),
        Err(prompt) => Ok(Step::Ask(*prompt)),
    }
}

fn insert_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("name", PromptInput::Text(name)) => check_name(name),
        _ => super::insert::check(state, prompt, input),
    }
}

fn write_next(state: &PromptState<'_>) -> Result<Step> {
    let mut params = serde_json::Map::new();
    match state.answer("source") {
        None => {
            let words = Accept::keywords([
                option("objects", OPTION_OBJECTS, Some('o')),
                option("drawing", OPTION_DRAWING, Some('d')),
            ]);
            return Ok(Step::Ask(
                Prompt::new("source", WRITE_SOURCE.message_id, text(1))
                    .or(words)
                    .with_default(PromptInput::Keyword("objects".to_owned())),
            ));
        }
        Some(PromptInput::Text(name)) => {
            params.insert("block".to_owned(), serde_json::json!(name));
        }
        Some(input) if keyword_of(input) == Some("objects") => {
            let base = state.answer("base").and_then(|i| point_of(state, i));
            let Some(base) = base else {
                return Ok(Step::Ask(Prompt::new(
                    "base",
                    BASE.message_id,
                    point_accept(),
                )));
            };
            let Some(objects) = selection_answer(state, "objects") else {
                return Ok(Step::Ask(Prompt::new(
                    "objects",
                    OBJECTS.message_id,
                    entity_selection(),
                )));
            };
            params.insert("base".to_owned(), serde_json::json!([base.x, base.y]));
            params.insert("objects".to_owned(), serde_json::json!(objects));
        }
        Some(_) => {}
    }
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(Step::Ask(Prompt::new(
            "path",
            WRITE_PATH.message_id,
            text(1),
        )));
    };
    params.insert("path".to_owned(), serde_json::json!(path));
    done(params.into())
}

fn write_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("source", PromptInput::Text(name)) => block_named(state.snapshot, name).map(|_| ()),
        ("path", PromptInput::Text(path)) => check_target(path),
        _ => accept_all(state, prompt, input),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(INSERT_FILE, INSERT_LABEL, INSERT_DESCRIPTION, insert_file)
            .with_permissions([Permission::Edit, Permission::FileRead])
            .with_prompt(machine(insert_next, insert_check)),
        spec(WRITE, WRITE_LABEL, WRITE_DESCRIPTION, write)
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read, Permission::FileWrite])
            .with_prompt(machine(write_next, write_check)),
    ]
}
