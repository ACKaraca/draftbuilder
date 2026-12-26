//! INSERT (`draftbuilder.block.insert`): places references of a block definition.

use std::collections::BTreeMap;

use arc_base::math::{Point2, Vector3};
use arc_base::{ObjectId, Result};
use arc_command::{
    Accept, CommandSpec, Context, KeywordOption, Prompt, PromptInput, PromptState, Step,
};
use arc_doc::{Snapshot, Value};
use arc_draft::attribute::Attribute;
use arc_draft::types::{BLOCK_REF, entity};
use schemars::JsonSchema;
use serde::Deserialize;

use super::attribute::{attributes_of, change, defaults, told_values, value_prompt};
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
/// As [`change`].
pub(super) fn attributes(
    snapshot: &Snapshot,
    block: ObjectId,
    given: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Value>> {
    if snapshot.resolve(block).is_err() {
        // A definition made by this command has none.
        return Ok(BTreeMap::new());
    }
    let attributes = attributes_of(snapshot, block)?;
    let mut out = defaults(&attributes);
    change(&attributes, &mut out, given)?;
    Ok(out)
}

fn run(ctx: &mut Context<'_>, p: BlockInsertParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    place(ctx, &snapshot, &p)
}

/// Places the references in the drawing `snapshot`, which has the block.
pub(super) fn place(
    ctx: &mut Context<'_>,
    snapshot: &Snapshot,
    p: &BlockInsertParams,
) -> Result<Created> {
    let block = block_named(snapshot, &p.name)?;
    let attributes = attributes(snapshot, block, &p.attributes)?;
    let placed = Placed {
        points: &p.points,
        scale: p.scale,
        rotation: p.rotation,
    };
    let made = references(ctx, snapshot, BLOCK_REF, block, &placed, Some(&attributes))?;
    remember(ctx, &p.name);
    Ok(made)
}

/// Where and how references are placed.
pub(crate) struct Placed<'a> {
    pub(crate) points: &'a [[f64; 2]],
    pub(crate) scale: Option<[f64; 2]>,
    pub(crate) rotation: Option<f64>,
}

/// The scale and the rotation of `p`.
pub(crate) fn check_placed(p: &Placed<'_>) -> Result<([f64; 2], f64)> {
    let [x, y] = p.scale.unwrap_or([1.0, 1.0]);
    check_finite("scale", &[x, y])?;
    if x == 0.0 || y == 0.0 {
        return Err(invalid("scale"));
    }
    let rotation = p.rotation.unwrap_or(0.0);
    check_finite("rotation", &[rotation])?;
    Ok(([x, y], rotation))
}

/// Places references of the type `key` to `object`, a block or the link of another drawing.
pub(super) fn references(
    ctx: &mut Context<'_>,
    snapshot: &Snapshot,
    key: &str,
    object: ObjectId,
    p: &Placed<'_>,
    attributes: Option<&BTreeMap<String, Value>>,
) -> Result<Created> {
    let ([x, y], rotation) = check_placed(p)?;
    let mut creator = Creator::new(snapshot)?;
    for point in p.points {
        check_finite("points", point)?;
        let mut values = vec![
            (entity::KIND, Value::Reference(object)),
            (
                entity::REF_POSITION,
                Value::Point2(Point2::new(point[0], point[1])),
            ),
            (
                entity::REF_SCALE,
                Value::Vector3(Vector3::new(x, y, x.abs())),
            ),
            (entity::REF_ROTATION, Value::F64(rotation)),
        ];
        if let Some(attributes) = attributes {
            values.push((entity::REF_ATTRIBUTES, Value::Map(attributes.clone())));
        }
        creator.add(ctx, key, values)?;
    }
    Ok(creator.finish(ctx))
}

/// Where a command places references: what the prompts of [`placement`] gave.
pub(crate) struct Given {
    pub(crate) points: Vec<[f64; 2]>,
    scale: Option<[f64; 2]>,
    rotation: Option<f64>,
}

impl Given {
    /// The parameters of the command, with the place.
    pub(crate) fn with(&self, mut params: serde_json::Value) -> Result<Step> {
        params["points"] = serde_json::json!(self.points);
        params["scale"] = serde_json::json!(self.scale);
        params["rotation"] = serde_json::json!(self.rotation);
        done(params)
    }
}

/// The points, the scale and the rotation the answers give, or the prompt for the next of them. `words` are
/// further options at the first point.
pub(crate) fn placement(
    state: &PromptState<'_>,
    words: Vec<KeywordOption>,
) -> std::result::Result<Given, Box<Prompt>> {
    let mut given = Given {
        points: Vec::new(),
        scale: None,
        rotation: None,
    };
    let (mut repeat, mut end) = (false, false);
    for answer in state.answers {
        match (answer.key.as_str(), &answer.input) {
            ("scale", PromptInput::Number(q)) => given.scale = Some([q.value(); 2]),
            ("rotation", PromptInput::Angle(radians)) => given.rotation = Some(*radians),
            ("point", input) => match keyword_of(input) {
                Some("repeat") => repeat = true,
                Some("end") => end = true,
                _ => given
                    .points
                    .extend(point_of(state, input).map(|p| [p.x, p.y])),
            },
            _ => {}
        }
    }
    if end || (!repeat && !given.points.is_empty()) {
        return Ok(given);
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
            let prompt = Prompt::new("point", POINT.message_id, point_accept());
            if given.points.is_empty() {
                let mut all = vec![
                    option("scale", OPTION_SCALE, Some('s')),
                    option("rotation", OPTION_ROTATION, Some('r')),
                    option("repeat", OPTION_REPEAT, None),
                ];
                all.extend(words);
                prompt.or(Accept::keywords(all))
            } else {
                // One scale and rotation hold for all references of a command.
                prompt
                    .or(Accept::keywords([option("end", OPTION_END, None)]))
                    .with_default(PromptInput::Keyword("end".to_owned()))
            }
        }
    };
    Err(Box::new(prompt))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        return Ok(Step::Ask(known_name_prompt(state)));
    };
    let given = match placement(state, Vec::new()) {
        Ok(given) => given,
        Err(prompt) => return Ok(Step::Ask(*prompt)),
    };
    let attributes = attributes_of(state.snapshot, block_named(state.snapshot, name)?)?;
    let default = |a: &Attribute| a.default.clone();
    if let Some(prompt) = value_prompt(state, &attributes, |a| !a.preset, default) {
        return Ok(Step::Ask(prompt));
    }
    given.with(serde_json::json!({"name": name, "attributes": told_values(state)}))
}

pub(crate) fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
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
