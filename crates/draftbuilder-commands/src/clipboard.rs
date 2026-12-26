//! Clipboard commands (area `clipboard`): COPYCLIP, COPYBASE and CUTCLIP keep entities of the current
//! space, and PASTECLIP, PASTEORIG and PASTEBLOCK place them in the current space of any drawing the
//! application has open, with the layers, styles and blocks they use. Lengths are converted between the
//! units of the two spaces.
//!
//! The content is a snapshot of the source drawing, so it is exact and changes no more when the source
//! does.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use arc_base::math::{Point2, Vector3};
use arc_base::{Error, ObjectId, Result};
use arc_command::{
    CommandSpec, Context, IdParam, Permission, Prompt, PromptState, Registry, Step, UndoBehavior,
};
use arc_doc::{FieldPath, Header, Snapshot, Value};
use arc_draft::TransformParam;
use arc_draft::display::{DisplayOptions, entity_list_with_links};
use arc_draft::types::{self, BLOCK, BLOCK_REF, SpaceUnit, entity, reference_at, table};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::block::attribute::unit_of;
use crate::draw::create::{Creator, accept_all, done, machine};
use crate::error::{Message, codes};
use crate::layout::box_of;
use crate::modify::transform::transform_entities;
use crate::modify::{
    entities, entity_key, entity_selection, erase_entities, follows, point, point_answer,
    refuse_associated_copy, refuse_locked, selection_answer, spec,
};
use crate::text::{check_finite, invalid, style_named};
use crate::transplant::transplant;
use crate::vocabulary::{Area, register_names};

/// What was copied: the drawing as it was, and the entities of it.
#[derive(Clone)]
pub(crate) struct Clip {
    pub(crate) source: Snapshot,
    /// The entities, in draw order.
    pub(crate) ids: Vec<ObjectId>,
    /// The point that a paste places, in units of the source space.
    pub(crate) base: [f64; 2],
    pub(crate) unit: SpaceUnit,
}

/// The clipboard of the application; every window and tab has its own command registry.
// shortcut: it ends with the application; pasting into another process needs a form on the system clipboard.
static CLIP: Mutex<Option<Clip>> = Mutex::new(None);
/// Whether something was copied since [`take_fresh`] was asked last.
static FRESH: AtomicBool = AtomicBool::new(false);

/// Whether something was copied since the last call. The window then puts a text on the system
/// clipboard, because the platform reports the paste shortcut only when there is one.
pub fn take_fresh() -> bool {
    FRESH.swap(false, Ordering::Relaxed)
}

fn stored() -> Result<Clip> {
    let clip = CLIP.lock().ok().and_then(|clip| clip.clone());
    clip.ok_or_else(|| Error::new(codes::CLIPBOARD_EMPTY))
}

/// Parameters of `draftbuilder.clipboard.copy` and `draftbuilder.clipboard.cut`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyParams {
    /// The entities of the current space.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
}

/// Parameters of `draftbuilder.clipboard.copy_base`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyBaseParams {
    /// The entities of the current space.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The point that a paste places at its position, in drawing units.
    pub base: [f64; 2],
}

/// What a copy returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Copied {
    /// The number of entities on the clipboard.
    pub objects: usize,
    /// The point that a paste places at its position, in drawing units.
    pub base: [f64; 2],
}

/// Parameters of `draftbuilder.clipboard.paste` and `draftbuilder.clipboard.paste_block`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteParams {
    /// The place of the base point of the content, in drawing units.
    pub position: [f64; 2],
}

/// Parameters of `draftbuilder.clipboard.paste_original`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteOriginalParams {}

/// What a paste returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Pasted {
    /// The new entities.
    pub ids: Vec<IdParam>,
    /// The names of layers, styles and blocks that differ in the two drawings; the content now uses
    /// those of this drawing.
    pub kept: Vec<String>,
}

const COPY_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-copy-label",
};
const COPY_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-copy-description",
};
const COPY_BASE_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-copy-base-label",
};
const COPY_BASE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-copy-base-description",
};
const CUT_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-cut-label",
};
const CUT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-cut-description",
};
const PASTE_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-paste-label",
};
const PASTE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-paste-description",
};
const PASTE_BLOCK_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-paste-block-label",
};
const PASTE_BLOCK_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-paste-block-description",
};
const PASTE_ORIGINAL_LABEL: Message = Message {
    message_id: "db-cmd-clipboard-paste-original-label",
};
const PASTE_ORIGINAL_DESCRIPTION: Message = Message {
    message_id: "db-cmd-clipboard-paste-original-description",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-modify-objects",
};
const BASE: Message = Message {
    message_id: "db-cmd-block-base",
};
const POSITION: Message = Message {
    message_id: "db-cmd-block-point",
};

fn space_of(snapshot: &Snapshot) -> Result<ObjectId> {
    crate::current_space(snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))
}

/// The lower left corner of the box around the entities; the origin when none has an extent.
fn corner(snapshot: &Snapshot, ids: &[ObjectId]) -> [f64; 2] {
    let options = DisplayOptions::default();
    let links = crate::links::of(snapshot);
    let boxes = ids.iter().filter_map(|id| {
        let list = entity_list_with_links(snapshot, links.as_ref(), *id, &options).ok()?;
        box_of(&list.primitives)
    });
    boxes
        .reduce(|a, b| a.union(&b))
        .map_or([0.0, 0.0], |b| [b.min().x, b.min().y])
}

/// The content that `objects` make.
pub(crate) fn clip_of(
    ctx: &Context<'_>,
    objects: &[IdParam],
    base: Option<[f64; 2]>,
) -> Result<Clip> {
    let source = ctx.snapshot().clone();
    let space = space_of(&source)?;
    let mut ids = Vec::new();
    for id in entities(&source, ctx.limits(), objects)? {
        let object = source.get(source.resolve(id)?)?;
        if object.header.owner != Some(space) {
            return Err(invalid("objects"));
        }
        if !follows(&entity_key(&source, id)?) {
            refuse_associated_copy(&source, id)?;
        }
        let order = match object.values.get(entity::DRAW_ORDER) {
            Some(Some(Value::I64(order))) => *order,
            _ => 0,
        };
        ids.push((order, id));
    }
    ids.sort_unstable();
    let ids: Vec<ObjectId> = ids.into_iter().map(|(_, id)| id).collect();
    if let Some(base) = &base {
        check_finite("base", base)?;
    }
    Ok(Clip {
        base: base.unwrap_or_else(|| corner(&source, &ids)),
        unit: unit_of(&source, space)?,
        ids,
        source,
    })
}

fn store(clip: Clip) -> Copied {
    let copied = Copied {
        objects: clip.ids.len(),
        base: clip.base,
    };
    // A poisoned lock only means that another command failed; the content is replaced whole.
    let mut slot = CLIP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = Some(clip);
    FRESH.store(true, Ordering::Relaxed);
    copied
}

fn copy(ctx: &mut Context<'_>, p: CopyParams) -> Result<Copied> {
    Ok(store(clip_of(ctx, &p.objects, None)?))
}

fn copy_base(ctx: &mut Context<'_>, p: CopyBaseParams) -> Result<Copied> {
    Ok(store(clip_of(ctx, &p.objects, Some(p.base))?))
}

fn cut(ctx: &mut Context<'_>, p: CopyParams) -> Result<Copied> {
    let clip = clip_of(ctx, &p.objects, None)?;
    refuse_locked(&clip.source, &clip.ids)?;
    erase_entities(ctx, &clip.ids)?;
    Ok(store(clip))
}

/// Places the content in the current space: its base point at `position`, or where it was.
fn place(ctx: &mut Context<'_>, position: Option<[f64; 2]>) -> Result<Pasted> {
    let clip = stored()?;
    let snapshot = ctx.snapshot().clone();
    let space = space_of(&snapshot)?;
    let factor = clip.unit.factor_to(unit_of(&snapshot, space)?);
    let base = clip.base.map(|c| c * factor);
    let to = position.unwrap_or(base);
    check_finite("position", &to)?;
    let mut creator = Creator::new(&snapshot)?;
    let made = transplant(ctx, &clip.source, &clip.ids, space, Some(&mut creator))?;
    let own_scale = scales_with_unit(ctx, &made.ids)?;
    let transform = TransformParam {
        mirror: None,
        scale: factor,
        rotation: 0.0,
        translation: [to[0] - base[0], to[1] - base[1]],
    };
    transform_entities(ctx, &made.ids, transform)?;
    if (factor - 1.0).abs() > f64::EPSILON {
        for (id, scale) in own_scale {
            ctx.txn()?.modify(id, FieldPath::new("scale"), scale)?;
        }
    }
    ctx.set_selection_after(made.ids.clone());
    Ok(Pasted {
        ids: made.ids.into_iter().map(IdParam).collect(),
        kept: made.kept.into_iter().collect(),
    })
}

/// The scales of the references among `ids` whose block has a unit: the reference converts the lengths of
/// such a block itself, so a conversion of the content must leave the scale.
fn scales_with_unit(
    ctx: &mut Context<'_>,
    ids: &[ObjectId],
) -> Result<Vec<(ObjectId, Option<Value>)>> {
    let snapshot = ctx.txn()?.snapshot();
    let mut out = Vec::new();
    for id in ids {
        if entity_key(snapshot, *id)? != BLOCK_REF {
            continue;
        }
        let values = &snapshot.get(snapshot.resolve(*id)?)?.values;
        if let Some(block) = reference_at(values, entity::KIND)
            && unit_of(snapshot, block)?.unit().is_some()
        {
            out.push((*id, values.get(entity::REF_SCALE).cloned().flatten()));
        }
    }
    Ok(out)
}

fn paste(ctx: &mut Context<'_>, p: PasteParams) -> Result<Pasted> {
    place(ctx, Some(p.position))
}

fn paste_original(ctx: &mut Context<'_>, _: PasteOriginalParams) -> Result<Pasted> {
    place(ctx, None)
}

/// A block name that the drawing does not have.
fn free_block_name(snapshot: &Snapshot) -> String {
    let mut n = 1_u64;
    loop {
        let name = format!("Pasted {n}");
        if style_named(snapshot, BLOCK, &name).is_none() {
            return name;
        }
        n += 1;
    }
}

fn paste_block(ctx: &mut Context<'_>, p: PasteParams) -> Result<Pasted> {
    check_finite("position", &p.position)?;
    let clip = stored()?;
    let snapshot = ctx.snapshot().clone();
    let block: ObjectId = ctx.new_id();
    let mut values = types::defaults(snapshot.registry(), BLOCK);
    for (index, value) in [
        (table::NAME, Value::String(free_block_name(&snapshot))),
        (
            table::BLOCK_BASE,
            Value::Point2(Point2::new(clip.base[0], clip.base[1])),
        ),
        (table::BLOCK_UNIT, Value::Enum(clip.unit.code())),
        (table::BLOCK_ATTRIBUTES, Value::List(Vec::new())),
    ] {
        if let Some(slot) = values.get_mut(index) {
            *slot = Some(value);
        }
    }
    ctx.txn()?.create(BLOCK, block, Header::default(), values)?;
    let made = transplant(ctx, &clip.source, &clip.ids, block, None)?;
    let mut creator = Creator::new(&snapshot)?;
    creator.add(
        ctx,
        BLOCK_REF,
        vec![
            (entity::KIND, Value::Reference(block)),
            (
                entity::REF_POSITION,
                Value::Point2(Point2::new(p.position[0], p.position[1])),
            ),
            (
                entity::REF_SCALE,
                Value::Vector3(Vector3::new(1.0, 1.0, 1.0)),
            ),
            (entity::REF_ATTRIBUTES, Value::Map([].into())),
        ],
    )?;
    Ok(Pasted {
        ids: creator.finish(ctx).ids,
        kept: made.kept.into_iter().collect(),
    })
}

fn copy_next(state: &PromptState<'_>) -> Result<Step> {
    match selection_answer(state, "objects") {
        Some(ids) => done(serde_json::json!({ "objects": ids })),
        None => Ok(Step::Ask(Prompt::new(
            "objects",
            OBJECTS.message_id,
            entity_selection(),
        ))),
    }
}

fn copy_base_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(base) = point_answer(state, "base") else {
        return Ok(Step::Ask(Prompt::new("base", BASE.message_id, point())));
    };
    match selection_answer(state, "objects") {
        Some(ids) => done(serde_json::json!({ "objects": ids, "base": base })),
        None => copy_next(state),
    }
}

fn paste_next(state: &PromptState<'_>) -> Result<Step> {
    stored()?;
    match point_answer(state, "position") {
        Some(position) => done(serde_json::json!({ "position": position })),
        None => Ok(Step::Ask(Prompt::new(
            "position",
            POSITION.message_id,
            point(),
        ))),
    }
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let reading = |command: CommandSpec| {
        command
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read])
    };
    for command in [
        reading(CommandSpec::new(
            "draftbuilder.clipboard.copy",
            COPY_LABEL.message_id,
            COPY_DESCRIPTION.message_id,
            copy,
        ))
        .with_prompt(machine(copy_next, accept_all)),
        reading(CommandSpec::new(
            "draftbuilder.clipboard.copy_base",
            COPY_BASE_LABEL.message_id,
            COPY_BASE_DESCRIPTION.message_id,
            copy_base,
        ))
        .with_prompt(machine(copy_base_next, accept_all)),
        spec(
            "draftbuilder.clipboard.cut",
            CUT_LABEL,
            CUT_DESCRIPTION,
            cut,
        )
        .with_prompt(machine(copy_next, accept_all)),
        spec(
            "draftbuilder.clipboard.paste",
            PASTE_LABEL,
            PASTE_DESCRIPTION,
            paste,
        )
        .with_prompt(machine(paste_next, accept_all)),
        spec(
            "draftbuilder.clipboard.paste_block",
            PASTE_BLOCK_LABEL,
            PASTE_BLOCK_DESCRIPTION,
            paste_block,
        )
        .with_prompt(machine(paste_next, accept_all)),
        spec(
            "draftbuilder.clipboard.paste_original",
            PASTE_ORIGINAL_LABEL,
            PASTE_ORIGINAL_DESCRIPTION,
            paste_original,
        ),
    ] {
        registry.register(command)?;
    }
    register_names(registry, Area::Clipboard)
}
