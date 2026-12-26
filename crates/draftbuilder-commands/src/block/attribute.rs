//! The attributes of blocks: ATTDEF (`draftbuilder.block.attribute_define`) adds or changes a
//! definition where a reference shows it, ATTEDIT (`draftbuilder.block.attribute_edit`) changes the
//! values of references, and ATTSYNC (`draftbuilder.block.attribute_sync`) gives the references of a
//! block the attributes its definition has.
//!
//! A definition belongs to its block, not to the drawing: the command takes a reference, and the place
//! and size as that reference shows them, so what is picked on the screen is what every reference draws.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::attribute::{Attribute, AttributeFormat, of_block, to_values};
use arc_draft::commands::{HAlignParam, VAlignParam};
use arc_draft::text::{DEFAULT_HEIGHT, content_ok};
use arc_draft::types::{
    BLOCK_REF, MAX_ATTRIBUTES, NAME_BYTES, SpaceUnit, TEXT_BYTES, entity, enum_at, f64_at,
    reference_at, table,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{block_named, known_name_prompt, point_accept};
use crate::draw::create::{done, machine, meters_per_unit};
use crate::draw::spec;
use crate::error::Message;
use crate::fold::fold;
use crate::modify::{entities, point_answer, refuse_locked, selection_answer};
use crate::text::style::check_name;
use crate::text::{check_finite, check_height, fixed_height, invalid, style_of, text};

/// Parameters of `draftbuilder.block.attribute_define`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttributeDefineParams {
    /// A reference of the block; the position, height and rotation are those of the text it shows.
    pub object: IdParam,
    /// The tag, without spaces; an attribute of the block with the tag is replaced.
    #[schemars(length(min = 1, max = 255))]
    pub tag: String,
    /// The question asked for the value; the tag when absent.
    #[serde(default)]
    #[schemars(length(max = 4096))]
    pub prompt: String,
    /// The value of new references; the given references get it when they have no value yet.
    #[serde(default)]
    #[schemars(length(max = 4096))]
    pub default: String,
    /// The justification point, in drawing units.
    pub position: [f64; 2],
    /// The text height in drawing units, above zero; absent takes the style's height, else 2.5.
    /// Refused when the style has a fixed height.
    #[serde(default)]
    pub height: Option<f64>,
    /// The rotation in radians.
    #[serde(default)]
    pub rotation: f64,
    /// The horizontal alignment at the position.
    #[serde(default)]
    pub halign: HAlignParam,
    /// The vertical alignment at the position.
    #[serde(default)]
    pub valign: VAlignParam,
    /// The name of a text style.
    #[serde(default)]
    pub style: Option<String>,
    /// Whether every reference has the default as its value.
    #[serde(default)]
    pub constant: bool,
    /// Whether the value is not drawn.
    #[serde(default)]
    pub invisible: bool,
    /// Whether an insertion takes the default without a question.
    #[serde(default)]
    pub preset: bool,
}

/// Parameters of `draftbuilder.block.attribute_edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttributeEditParams {
    /// The block references.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The new values by tag; the other values stay.
    pub values: BTreeMap<String, String>,
}

/// Parameters of `draftbuilder.block.attribute_sync`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttributeSyncParams {
    /// The name of the block.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
}

/// The references whose values changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AttributesChanged {
    /// The block references.
    pub references: Vec<IdParam>,
}

const DEFINE_LABEL: Message = Message {
    message_id: "db-cmd-block-attribute-define-label",
};
const DEFINE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-attribute-define-description",
};
const EDIT_LABEL: Message = Message {
    message_id: "db-cmd-block-attribute-edit-label",
};
const EDIT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-attribute-edit-description",
};
const SYNC_LABEL: Message = Message {
    message_id: "db-cmd-block-attribute-sync-label",
};
const SYNC_DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-attribute-sync-description",
};
const REFERENCE: Message = Message {
    message_id: "db-cmd-block-attribute-reference",
};
const TAG: Message = Message {
    message_id: "db-cmd-block-attribute-tag",
};
const QUESTION: Message = Message {
    message_id: "db-cmd-block-attribute-question",
};
const DEFAULT: Message = Message {
    message_id: "db-cmd-block-attribute-default",
};
const POSITION: Message = Message {
    message_id: "db-cmd-block-attribute-position",
};
const HEIGHT: Message = Message {
    message_id: "db-cmd-block-attribute-height",
};
const VALUE: Message = Message {
    message_id: "db-cmd-block-attribute-value",
};

/// The start of the key of the prompt for a value; the tag follows.
const VALUE_KEY: &str = "value:";

/// Where a block reference puts the content of its definition.
pub(crate) struct Placement {
    /// The definition.
    pub(crate) block: ObjectId,
    /// The base point of the definition.
    pub(crate) base: [f64; 2],
    /// The insertion point.
    pub(crate) position: [f64; 2],
    /// The scale per axis, with the factor from the unit of the block to that of the container.
    pub(crate) scale: [f64; 2],
    /// The rotation in radians.
    pub(crate) rotation: f64,
}

fn values_of(snapshot: &Snapshot, id: ObjectId) -> Result<&[Option<Value>]> {
    Ok(&snapshot.get(snapshot.resolve(id)?)?.values)
}

fn point_at(values: &[Option<Value>], index: usize) -> [f64; 2] {
    match values.get(index) {
        Some(Some(Value::Point2(p))) => [p.x, p.y],
        _ => [0.0, 0.0],
    }
}

/// The unit that the space or block `id` declares.
pub(crate) fn unit_of(snapshot: &Snapshot, id: ObjectId) -> Result<SpaceUnit> {
    // A space and a block keep their unit in the same field index.
    let code = enum_at(values_of(snapshot, id)?, table::BLOCK_UNIT);
    Ok(code.and_then(SpaceUnit::of).unwrap_or(SpaceUnit::Unitless))
}

impl Placement {
    /// The placement of the block reference `id`; another kind of object is refused.
    pub(crate) fn of(snapshot: &Snapshot, id: ObjectId) -> Result<Self> {
        let object = snapshot.get(snapshot.resolve(id)?)?;
        let is_reference = snapshot
            .iter_type(BLOCK_REF)?
            .any(|(_, reference)| reference.id == id);
        let block = reference_at(&object.values, entity::KIND)
            .filter(|_| is_reference)
            .ok_or_else(|| invalid("objects"))?;
        // The unit of the block counts, as in the display of the reference.
        let factor = match object.header.owner {
            Some(owner) => unit_of(snapshot, block)?.factor_to(unit_of(snapshot, owner)?),
            None => 1.0,
        };
        let scale = match object.values.get(entity::REF_SCALE) {
            Some(Some(Value::Vector3(v))) => [v.x * factor, v.y * factor],
            _ => [factor; 2],
        };
        Ok(Self {
            block,
            base: Self::base_of(snapshot, block)?,
            position: point_at(&object.values, entity::REF_POSITION),
            scale,
            rotation: f64_at(&object.values, entity::REF_ROTATION).unwrap_or(0.0),
        })
    }

    /// The base point of the definition `block`.
    pub(crate) fn base_of(snapshot: &Snapshot, block: ObjectId) -> Result<[f64; 2]> {
        Ok(point_at(values_of(snapshot, block)?, table::BLOCK_BASE))
    }

    /// The place in the container of the point `p` of the definition.
    pub(crate) fn place(&self, p: Point2) -> Point2 {
        let (sin, cos) = self.rotation.sin_cos();
        let x = (p.x - self.base[0]) * self.scale[0];
        let y = (p.y - self.base[1]) * self.scale[1];
        Point2::new(
            self.position[0] + x * cos - y * sin,
            self.position[1] + x * sin + y * cos,
        )
    }

    /// The point of the definition that the reference shows at `p`.
    fn origin_of(&self, p: [f64; 2]) -> Point2 {
        let (sin, cos) = self.rotation.sin_cos();
        let (x, y) = (p[0] - self.position[0], p[1] - self.position[1]);
        Point2::new(
            self.base[0] + (x * cos + y * sin) / self.scale[0],
            self.base[1] + (y * cos - x * sin) / self.scale[1],
        )
    }
}

/// The attribute definitions of `block`.
pub(crate) fn attributes_of(snapshot: &Snapshot, block: ObjectId) -> Result<Vec<Attribute>> {
    Ok(of_block(values_of(snapshot, block)?))
}

/// Changes `values` by `given`, whose tags compare without regard to case.
///
/// # Errors
///
/// `draft.block.attribute_unknown` for a tag that `attributes` do not define, and
/// `db.cmd.value_invalid` for a constant one and for a value that is too long or has control characters.
pub(super) fn change(
    attributes: &[Attribute],
    values: &mut BTreeMap<String, Value>,
    given: &BTreeMap<String, String>,
) -> Result<()> {
    for (tag, value) in given {
        let attribute = attributes
            .iter()
            .find(|a| fold(&a.tag) == fold(tag))
            .ok_or_else(|| {
                Error::new(arc_draft::error::codes::BLOCK_ATTRIBUTE_UNKNOWN)
                    .with_arg("tag", tag.as_str())
            })?;
        let lines_ok = if attribute.multiline {
            value.split('\n').all(content_ok)
        } else {
            content_ok(value)
        };
        if attribute.constant || !lines_ok || value.len() as u64 > TEXT_BYTES {
            return Err(invalid("attributes"));
        }
        values.insert(attribute.tag.clone(), Value::String(value.clone()));
    }
    Ok(())
}

/// The values a new reference with these attributes has.
pub(super) fn defaults(attributes: &[Attribute]) -> BTreeMap<String, Value> {
    attributes
        .iter()
        .map(|a| (a.tag.clone(), Value::String(a.default.clone())))
        .collect()
}

pub(crate) fn current(values: &[Option<Value>]) -> BTreeMap<String, Value> {
    match values.get(entity::REF_ATTRIBUTES) {
        Some(Some(Value::Map(map))) => map.clone(),
        _ => BTreeMap::new(),
    }
}

/// Gives every reference of `block` a value for each of `attributes` and no other. Returns the
/// references that changed.
fn synchronize(
    ctx: &mut Context<'_>,
    block: ObjectId,
    attributes: &[Attribute],
) -> Result<Vec<IdParam>> {
    let snapshot = ctx.snapshot().clone();
    let mut out = Vec::new();
    for (_, reference) in snapshot.iter_type(BLOCK_REF)? {
        if reference_at(&reference.values, entity::KIND) != Some(block) {
            continue;
        }
        let old = current(&reference.values);
        let mut new = defaults(attributes);
        for (tag, value) in &mut new {
            let kept = old.iter().find(|(t, _)| fold(t) == fold(tag));
            if let Some((_, kept)) = kept {
                *value = kept.clone();
            }
        }
        if new != old {
            set_values(ctx, reference.id, new)?;
            out.push(IdParam(reference.id));
        }
    }
    Ok(out)
}

fn set_values(ctx: &mut Context<'_>, id: ObjectId, values: BTreeMap<String, Value>) -> Result<()> {
    ctx.txn()?
        .modify(id, FieldPath::new("attributes"), Some(Value::Map(values)))
}

fn check_tag(tag: &str) -> Result<()> {
    if tag.is_empty()
        || tag.len() as u64 > NAME_BYTES
        || tag.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid("tag"));
    }
    Ok(())
}

fn check_text(field: &str, value: &str) -> Result<()> {
    if content_ok(value) && value.len() as u64 <= TEXT_BYTES {
        Ok(())
    } else {
        Err(invalid(field))
    }
}

fn define(ctx: &mut Context<'_>, p: AttributeDefineParams) -> Result<AttributesChanged> {
    check_tag(&p.tag)?;
    check_text("prompt", &p.prompt)?;
    check_text("default", &p.default)?;
    check_finite("position", &p.position)?;
    check_finite("rotation", &[p.rotation])?;
    let snapshot = ctx.snapshot().clone();
    let style = style_of(&snapshot, p.style.as_deref())?;
    let fixed = fixed_height(&snapshot, style);
    check_height(p.height, fixed)?;
    let placement = Placement::of(&snapshot, p.object.0)?;
    refuse_locked(&snapshot, &[p.object.0])?;
    let turn = p.rotation - placement.rotation;
    let mirrored = (placement.scale[0] < 0.0) != (placement.scale[1] < 0.0);
    let attribute = Attribute {
        tag: p.tag,
        prompt: p.prompt,
        default: p.default,
        constant: p.constant,
        invisible: p.invisible,
        preset: p.preset,
        multiline: false,
        position: placement.origin_of(p.position),
        format: AttributeFormat {
            height: p.height.or(fixed).unwrap_or(DEFAULT_HEIGHT) / placement.scale[1].abs(),
            rotation: if mirrored { -turn } else { turn },
            halign: p.halign as u32,
            valign: p.valign as u32,
            style,
            ..AttributeFormat::default()
        },
    };
    let mut attributes = attributes_of(&snapshot, placement.block)?;
    let tag = fold(&attribute.tag);
    if let Some(old) = attributes.iter_mut().find(|a| fold(&a.tag) == tag) {
        *old = attribute;
    } else if attributes.len() as u64 >= MAX_ATTRIBUTES {
        return Err(invalid("tag"));
    } else {
        attributes.push(attribute);
    }
    let (data, formats) = to_values(&attributes);
    let txn = ctx.txn()?;
    let block = placement.block;
    txn.modify(block, FieldPath::new("attributes"), Some(data))?;
    txn.modify(block, FieldPath::new("attribute_formats"), Some(formats))?;
    Ok(AttributesChanged {
        references: synchronize(ctx, block, &attributes)?,
    })
}

fn edit(ctx: &mut Context<'_>, p: AttributeEditParams) -> Result<AttributesChanged> {
    let snapshot = ctx.snapshot().clone();
    let ids = entities(&snapshot, ctx.limits(), &p.objects)?;
    refuse_locked(&snapshot, &ids)?;
    let mut references = Vec::new();
    for id in ids {
        let attributes = attributes_of(&snapshot, Placement::of(&snapshot, id)?.block)?;
        let old = current(values_of(&snapshot, id)?);
        let mut new = old.clone();
        change(&attributes, &mut new, &p.values)?;
        if new != old {
            set_values(ctx, id, new)?;
            references.push(IdParam(id));
        }
    }
    Ok(AttributesChanged { references })
}

fn sync(ctx: &mut Context<'_>, p: AttributeSyncParams) -> Result<AttributesChanged> {
    let snapshot = ctx.snapshot().clone();
    let block = block_named(&snapshot, &p.name)?;
    let attributes = attributes_of(&snapshot, block)?;
    Ok(AttributesChanged {
        references: synchronize(ctx, block, &attributes)?,
    })
}

fn reference_prompt() -> Prompt {
    let accept = Accept::Selection {
        min: 1,
        max: Some(1),
        types: vec![BLOCK_REF.to_owned()],
    };
    Prompt::new("object", REFERENCE.message_id, accept)
}

/// The reference picked at [`reference_prompt`].
fn picked(state: &PromptState<'_>) -> Option<ObjectId> {
    selection_answer(state, "object")?.first()?.parse().ok()
}

fn told(state: &PromptState<'_>, key: &str) -> Option<String> {
    match state.answer(key)? {
        PromptInput::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// The prompt for a text that may stay `offered`.
fn offering(key: &str, message: Message, offered: &str) -> Prompt {
    Prompt::new(key, message.message_id, text(0))
        .with_default(PromptInput::Text(offered.to_owned()))
}

/// The prompt for the first value not told yet; `ask` chooses the attributes, and `offered` gives the
/// value Enter takes.
pub(super) fn value_prompt(
    state: &PromptState<'_>,
    attributes: &[Attribute],
    ask: impl Fn(&Attribute) -> bool,
    offered: impl Fn(&Attribute) -> String,
) -> Option<Prompt> {
    let attribute = attributes
        .iter()
        .filter(|a| !a.constant && ask(a))
        .find(|a| state.answer(&format!("{VALUE_KEY}{}", a.tag)).is_none())?;
    let question = if attribute.prompt.is_empty() {
        &attribute.tag
    } else {
        &attribute.prompt
    };
    Some(
        offering(
            &format!("{VALUE_KEY}{}", attribute.tag),
            VALUE,
            &offered(attribute),
        )
        .with_arg("question", question.as_str()),
    )
}

/// The values told at [`value_prompt`], by tag.
pub(super) fn told_values(state: &PromptState<'_>) -> BTreeMap<String, String> {
    let tags: BTreeSet<&str> = state
        .answers
        .iter()
        .filter_map(|a| a.key.strip_prefix(VALUE_KEY))
        .collect();
    tags.into_iter()
        .filter_map(|tag| Some((tag.to_owned(), told(state, &format!("{VALUE_KEY}{tag}"))?)))
        .collect()
}

fn define_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(object) = picked(state) else {
        return Ok(Step::Ask(reference_prompt()));
    };
    let Some(tag) = told(state, "tag") else {
        return Ok(Step::Ask(Prompt::new("tag", TAG.message_id, text(1))));
    };
    let Some(prompt) = told(state, "prompt") else {
        return Ok(Step::Ask(offering("prompt", QUESTION, "")));
    };
    let Some(default) = told(state, "default") else {
        return Ok(Step::Ask(offering("default", DEFAULT, "")));
    };
    let Some(position) = point_answer(state, "position") else {
        let prompt = Prompt::new("position", POSITION.message_id, point_accept());
        return Ok(Step::Ask(prompt));
    };
    let unit = meters_per_unit(state.snapshot);
    let Some(PromptInput::Distance(height)) = state.answer("height") else {
        return Ok(Step::Ask(
            Prompt::new("height", HEIGHT.message_id, Accept::distance())
                .with_default(PromptInput::Distance(DEFAULT_HEIGHT * unit)),
        ));
    };
    done(serde_json::json!({
        "object": object.to_string(), "tag": tag, "prompt": prompt, "default": default,
        "position": position, "height": height / unit
    }))
}

fn define_check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("tag", PromptInput::Text(tag)) => check_tag(tag),
        ("height", PromptInput::Distance(height)) => check_height(Some(*height), None),
        _ => Ok(()),
    }
}

fn edit_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(object) = picked(state) else {
        return Ok(Step::Ask(reference_prompt()));
    };
    let block = Placement::of(state.snapshot, object)?.block;
    let attributes = attributes_of(state.snapshot, block)?;
    let values = Value::Map(current(values_of(state.snapshot, object)?));
    let shown = |a: &Attribute| a.value(Some(&values)).unwrap_or(&a.default).to_owned();
    if let Some(prompt) = value_prompt(state, &attributes, |_| true, shown) {
        return Ok(Step::Ask(prompt));
    }
    done(serde_json::json!({
        "objects": [object.to_string()], "values": told_values(state)
    }))
}

fn edit_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    if let ("object", PromptInput::Selection(ids)) = (prompt.key.as_str(), input) {
        for id in ids {
            let block = Placement::of(state.snapshot, *id)?.block;
            if attributes_of(state.snapshot, block)?
                .iter()
                .all(|a| a.constant)
            {
                return Err(Error::new(crate::error::codes::BLOCK_NO_ATTRIBUTES));
            }
        }
    }
    Ok(())
}

fn sync_next(state: &PromptState<'_>) -> Result<Step> {
    match told(state, "name") {
        Some(name) => done(serde_json::json!({ "name": name })),
        None => Ok(Step::Ask(known_name_prompt(state))),
    }
}

fn sync_check(state: &PromptState<'_>, _: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) => {
            check_name(name)?;
            block_named(state.snapshot, name).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.block.attribute_define",
            DEFINE_LABEL,
            DEFINE_DESCRIPTION,
            define,
        )
        .with_prompt(machine(define_next, define_check)),
        spec(
            "draftbuilder.block.attribute_edit",
            EDIT_LABEL,
            EDIT_DESCRIPTION,
            edit,
        )
        .with_prompt(machine(edit_next, edit_check)),
        spec(
            "draftbuilder.block.attribute_sync",
            SYNC_LABEL,
            SYNC_DESCRIPTION,
            sync,
        )
        .with_prompt(machine(sync_next, sync_check)),
    ]
}
