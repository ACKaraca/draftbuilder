//! INSERT (`draftbuilder.block.insert`): places references of a block definition.

use std::collections::BTreeMap;

use arc_base::math::{Point2, Vector3};
use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, CommandSpec, Context, Prompt, PromptInput, PromptState, Step};
use arc_doc::{Snapshot, Value};
use arc_draft::types::{BLOCK_REF, entity, table, text_at};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{block_named, known_name_prompt, point_accept, remember};
use crate::draw::create::{
    Created, Creator, OPTION_END, done, keyword_of, machine, option, point_of,
};
use crate::draw::spec;
use crate::error::Message;
use crate::text::{check_finite, invalid};

/// Parameters of `draftbuilder.block.insert`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockInsertParams {
    /// The name of the block.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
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
    pub attributes: BTreeMap<String, String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-block-insert-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-block-insert-description",
};
const POINT: Message = Message {
    message_id: "db-cmd-block-point",
};
const SCALE: Message = Message {
    message_id: "db-cmd-block-scale",
};
const ROTATION: Message = Message {
    message_id: "db-cmd-block-rotation",
};
const OPTION_SCALE: Message = Message {
    message_id: "db-cmd-block-option-scale",
};
const OPTION_ROTATION: Message = Message {
    message_id: "db-cmd-block-option-rotation",
};
const OPTION_REPEAT: Message = Message {
    message_id: "db-cmd-block-option-repeat",
};

/// The attribute values of a new reference of `block`: the defaults of the definition, changed by
/// `given`.
///
/// # Errors
///
/// `draft.block.attribute_unknown` for a tag the block does not define, and `db.cmd.value_invalid` for a
/// constant one.
pub(super) fn attributes(
    snapshot: &Snapshot,
    block: ObjectId,
    given: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Value>> {
    let Ok(handle) = snapshot.resolve(block) else {
        // A definition made by this command has none.
        return Ok(BTreeMap::new());
    };
    let definition = snapshot.get(handle)?;
    let mut out = BTreeMap::new();
    let mut constant = Vec::new();
    if let Some(Some(Value::List(list))) = definition.values.get(table::BLOCK_ATTRIBUTES) {
        for attribute in list {
            if let Value::Record(fields) = attribute
                && let Some(tag) = text_at(fields, 0)
            {
                let default = text_at(fields, 2).unwrap_or_default();
                out.insert(tag.to_owned(), Value::String(default.to_owned()));
                if matches!(fields.get(3), Some(Some(Value::Bool(true)))) {
                    constant.push(tag);
                }
            }
        }
    }
    for (tag, value) in given {
        if constant.contains(&tag.as_str()) {
            return Err(invalid("attributes"));
        }
        let slot = out.get_mut(tag).ok_or_else(|| {
            Error::new(arc_draft::error::codes::BLOCK_ATTRIBUTE_UNKNOWN)
                .with_arg("tag", tag.as_str())
        })?;
        *slot = Value::String(value.clone());
    }
    Ok(out)
}

fn run(ctx: &mut Context<'_>, p: BlockInsertParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let block = block_named(&snapshot, &p.name)?;
    let [x, y] = p.scale.unwrap_or([1.0, 1.0]);
    check_finite("scale", &[x, y])?;
    if x == 0.0 || y == 0.0 {
        return Err(invalid("scale"));
    }
    let rotation = p.rotation.unwrap_or(0.0);
    check_finite("rotation", &[rotation])?;
    let attributes = attributes(&snapshot, block, &p.attributes)?;
    let mut creator = Creator::new(&snapshot)?;
    for point in &p.points {
        check_finite("points", point)?;
        creator.add(
            ctx,
            BLOCK_REF,
            vec![
                (entity::KIND, Value::Reference(block)),
                (
                    entity::REF_POSITION,
                    Value::Point2(Point2::new(point[0], point[1])),
                ),
                (
                    entity::REF_SCALE,
                    Value::Vector3(Vector3::new(x, y, x.abs())),
                ),
                (entity::REF_ROTATION, Value::F64(rotation)),
                (entity::REF_ATTRIBUTES, Value::Map(attributes.clone())),
            ],
        )?;
    }
    remember(ctx, &p.name);
    Ok(creator.finish(ctx))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        return Ok(Step::Ask(known_name_prompt(state)));
    };
    let mut points = Vec::new();
    let mut scale = None;
    let mut rotation = None;
    let (mut repeat, mut end) = (false, false);
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("scale", PromptInput::Number(q)) => scale = Some([q.value(); 2]),
            ("rotation", PromptInput::Angle(radians)) => rotation = Some(*radians),
            ("point", input) => match keyword_of(input) {
                Some("repeat") => repeat = true,
                Some("end") => end = true,
                _ => points.extend(point_of(state, input).map(|p| [p.x, p.y])),
            },
            _ => {}
        }
    }
    if end || (!repeat && !points.is_empty()) {
        return done(serde_json::json!({
            "name": name, "points": points, "scale": scale, "rotation": rotation
        }));
    }
    let last = state.answers.last();
    let prompt = match last.and_then(|a| keyword_of(&a.input)) {
        Some("scale") => Prompt::new(
            "scale",
            SCALE.message_id,
            Accept::Number {
                dimension: arc_base::Dimension::NONE,
                min: None,
                max: None,
                integer: false,
            },
        ),
        Some("rotation") => Prompt::new(
            "rotation",
            ROTATION.message_id,
            Accept::Angle {
                min: None,
                max: None,
            },
        ),
        _ => {
            let mut words = vec![
                option("scale", OPTION_SCALE, Some('s')),
                option("rotation", OPTION_ROTATION, Some('r')),
            ];
            let prompt = Prompt::new("point", POINT.message_id, point_accept());
            if points.is_empty() {
                words.push(option("repeat", OPTION_REPEAT, None));
                prompt.or(Accept::keywords(words))
            } else {
                // One scale and rotation hold for all references of a command.
                prompt
                    .or(Accept::keywords([option("end", OPTION_END, None)]))
                    .with_default(PromptInput::Keyword("end".to_owned()))
            }
        }
    };
    Ok(Step::Ask(prompt))
}

fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("name", PromptInput::Text(name)) => block_named(state.snapshot, name).map(|_| ()),
        ("scale", PromptInput::Number(q)) if q.value() == 0.0 => Err(invalid("scale")),
        _ => Ok(()),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.block.insert", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
