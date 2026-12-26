//! BLOCK (`draftbuilder.block.define`): makes a block definition of entities of the current space, or
//! replaces the content of one, so every reference of it changes in the same undo step.

use arc_base::math::{Point2, Vector2, Vector3};
use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Header, Value};
use arc_draft::attribute::to_values;
use arc_draft::types::{self, BLOCK, BLOCK_REF, entity, table};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::attribute::{Placement, attributes_of};
use super::{block_named, name_prompt, point_accept, remember};
use crate::draw::create::{Creator, done, keyword_of, machine, option, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::{
    copy_entities, entities, entity_key, entity_selection, erase_entities, follows, refer,
    refuse_associated_copy, refuse_dependents, refuse_locked, selection_answer,
};
use crate::select::candidates::entities_of;
use crate::text::style::check_name;
use crate::text::{check_finite, invalid};

/// What happens to the entities a block is made of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sources {
    /// A reference of the block takes their place.
    #[default]
    Convert,
    /// They stay, and the block gets copies.
    Keep,
    /// They leave the drawing.
    Delete,
}

/// Parameters of `draftbuilder.block.define`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockDefineParams {
    /// The name.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
    /// The entities of the current space the block is made of.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The point of the block that an insertion point places, in drawing units.
    pub base: [f64; 2],
    /// What happens to the entities.
    #[serde(default)]
    pub sources: Sources,
    /// Whether a block with the name gets the new content; refused when absent and there is one.
    #[serde(default)]
    pub redefine: bool,
    /// The description; that of a redefined block stays when absent.
    #[serde(default)]
    #[schemars(length(max = 4096))]
    pub description: Option<String>,
}

/// The result of `draftbuilder.block.define`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BlockDefineResult {
    /// The block definition.
    pub block: IdParam,
    /// The reference that took the place of the entities.
    pub reference: Option<IdParam>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-block-define-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-define-description",
};
const REDEFINE: Message = Message {
    message_id: "db-cmd-block-redefine",
};
const BASE: Message = Message {
    message_id: "db-cmd-block-base",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-modify-objects",
};
const OPTION_KEEP: Message = Message {
    message_id: "db-cmd-block-option-keep",
};
const OPTION_DELETE: Message = Message {
    message_id: "db-cmd-block-option-delete",
};
const OPTION_YES: Message = Message {
    message_id: "db-cmd-modify-option-yes",
};
const OPTION_NO: Message = Message {
    message_id: "db-cmd-modify-option-no",
};

/// The index of `description` in the values of a block.
const BLOCK_DESCRIPTION: usize = table::BLOCK_UNIT + 1;

/// Frees the dimensions and hatches that would refer across the border of the block: those of `ids`
/// from other entities, and others from `ids`. Another kind that refers across it is refused.
fn cut_references(ctx: &mut Context<'_>, ids: &[ObjectId]) -> Result<()> {
    let snapshot = ctx.snapshot().clone();
    let mut outside = std::collections::BTreeSet::new();
    for id in ids {
        if follows(&entity_key(&snapshot, *id)?) {
            refer(ctx, *id, *id, |e| ids.contains(&e).then_some(e))?;
        } else {
            refuse_associated_copy(&snapshot, *id)?;
        }
        for referrer in snapshot.referrers(*id) {
            let source = referrer.source;
            if !ids.contains(&source) && entity_key(&snapshot, source).is_ok_and(|k| follows(&k)) {
                outside.insert(source);
            }
        }
    }
    let outside: Vec<ObjectId> = outside.into_iter().collect();
    refuse_locked(&snapshot, &outside)?;
    for id in outside {
        refer(ctx, id, id, |e| (!ids.contains(&e)).then_some(e))?;
    }
    let changed = ctx.txn()?.snapshot().clone();
    refuse_dependents(&changed, ids)
}

/// The definition with the parameters, new or with its old content erased.
fn definition(ctx: &mut Context<'_>, p: &BlockDefineParams) -> Result<ObjectId> {
    let snapshot = ctx.snapshot().clone();
    let base = Value::Point2(Point2::new(p.base[0], p.base[1]));
    let description = p.description.clone().map(Value::String);
    if let Ok(block) = block_named(&snapshot, &p.name) {
        if !p.redefine {
            return Err(Error::new(codes::BLOCK_EXISTS).with_detail("name", p.name.as_str()));
        }
        erase_entities(ctx, &entities_of(&snapshot, block))?;
        // The attributes keep their place from the base point.
        let old = Placement::base_of(&snapshot, block)?;
        let mut attributes = attributes_of(&snapshot, block)?;
        for attribute in &mut attributes {
            attribute.position += Vector2::new(p.base[0] - old[0], p.base[1] - old[1]);
        }
        let txn = ctx.txn()?;
        txn.modify(block, FieldPath::new("base_point"), Some(base))?;
        if !attributes.is_empty() {
            let data = to_values(&attributes).0;
            txn.modify(block, FieldPath::new("attributes"), Some(data))?;
        }
        if description.is_some() {
            txn.modify(block, FieldPath::new("description"), description)?;
        }
        return Ok(block);
    }
    let mut values = types::defaults(snapshot.registry(), BLOCK);
    values[table::NAME] = Some(Value::String(p.name.clone()));
    values[table::BLOCK_BASE] = Some(base);
    values[BLOCK_DESCRIPTION] = description;
    values[table::BLOCK_ATTRIBUTES] = Some(Value::List(Vec::new()));
    let block: ObjectId = ctx.new_id();
    ctx.txn()?.create(BLOCK, block, Header::default(), values)?;
    Ok(block)
}

fn run(ctx: &mut Context<'_>, p: BlockDefineParams) -> Result<BlockDefineResult> {
    check_name(&p.name)?;
    check_finite("base", &p.base)?;
    let snapshot = ctx.snapshot().clone();
    let space = crate::current_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let mut ids = entities(&snapshot, ctx.limits(), &p.objects)?;
    for id in &ids {
        if snapshot.get(snapshot.resolve(*id)?)?.header.owner != Some(space) {
            return Err(invalid("objects"));
        }
    }
    if p.sources == Sources::Keep {
        ids = copy_entities(ctx, &ids)?;
    } else {
        refuse_locked(&snapshot, &ids)?;
        cut_references(ctx, &ids)?;
    }
    let block = definition(ctx, &p)?;
    for id in &ids {
        ctx.txn()?.relink(*id, Some(block))?;
    }
    let reference = if p.sources == Sources::Convert {
        let mut creator = Creator::new(&snapshot)?;
        creator.add(
            ctx,
            BLOCK_REF,
            vec![
                (entity::KIND, Value::Reference(block)),
                (
                    entity::REF_POSITION,
                    Value::Point2(Point2::new(p.base[0], p.base[1])),
                ),
                (
                    entity::REF_SCALE,
                    Value::Vector3(Vector3::new(1.0, 1.0, 1.0)),
                ),
                (
                    entity::REF_ATTRIBUTES,
                    Value::Map(super::insert::attributes(&snapshot, block, &[].into())?),
                ),
            ],
        )?;
        creator.finish(ctx).ids.into_iter().next()
    } else {
        None
    };
    remember(ctx, &p.name);
    Ok(BlockDefineResult {
        block: IdParam(block),
        reference,
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let mut name = None;
    let mut redefine = false;
    let mut sources = "convert";
    let mut base = None;
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("name", PromptInput::Text(text)) => name = Some(text.clone()),
            ("redefine", input) if keyword_of(input) == Some("yes") => redefine = true,
            ("redefine", _) => name = None,
            ("base", input) => match keyword_of(input) {
                Some("keep") => sources = "keep",
                Some("delete") => sources = "delete",
                _ => base = point_of(state, input),
            },
            _ => {}
        }
    }
    let Some(name) = name else {
        return Ok(Step::Ask(name_prompt()));
    };
    if !redefine && block_named(state.snapshot, &name).is_ok() {
        let accept = Accept::keywords([
            option("yes", OPTION_YES, Some('y')),
            option("no", OPTION_NO, Some('n')),
        ]);
        return Ok(Step::Ask(
            Prompt::new("redefine", REDEFINE.message_id, accept)
                .with_default(PromptInput::Keyword("no".to_owned())),
        ));
    }
    let Some(base) = base else {
        let words = Accept::keywords([
            option("keep", OPTION_KEEP, Some('k')),
            option("delete", OPTION_DELETE, Some('d')),
        ]);
        return Ok(Step::Ask(
            Prompt::new("base", BASE.message_id, point_accept()).or(words),
        ));
    };
    let Some(objects) = selection_answer(state, "objects") else {
        return Ok(Step::Ask(Prompt::new(
            "objects",
            OBJECTS.message_id,
            entity_selection(),
        )));
    };
    done(serde_json::json!({
        "name": name, "objects": objects, "base": [base.x, base.y], "sources": sources,
        "redefine": redefine
    }))
}

fn check(_: &PromptState<'_>, _: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) => check_name(name),
        _ => Ok(()),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.block.define", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
