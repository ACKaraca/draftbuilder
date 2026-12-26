//! DIMSTYLE (`draftbuilder.dimension.style`): creates the dimension style of a name, or changes the
//! values given of the style that has it, and makes it the one the dimension prompts use. Every
//! dimension that uses the style follows.
//!
//! The values are the ones a drawing file keeps. The others of the foundation's style are reached
//! with `core.draft.style.modify`.

use arc_base::{Dimension, ObjectId, Quantity, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Header, Snapshot, Value};
use arc_draft::style::DIM_STYLE;
use arc_draft::types;
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{CURRENT_STYLE, STYLE, spec};
use crate::draw::create::{done, from_meters, machine, meters_per_unit};
use crate::error::Message;
use crate::fold::fold;
use crate::text::style::check_name;
use crate::text::{invalid, style_named, text};
use arc_draft::dimension::DIMENSION;

/// The style a drawing file gives a dimension that names none.
const STANDARD: &str = "Standard";

/// Parameters of `draftbuilder.dimension.style`. A value left out keeps the style's, or takes the
/// default in a new style. Sizes are in drawing units before the overall scale.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionStyleParams {
    /// The name, compared without regard to case.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
    /// The scale of every size of the style, above zero.
    #[serde(default)]
    pub overall_scale: Option<f64>,
    /// The height of the text, above zero.
    #[serde(default)]
    pub text_height: Option<f64>,
    /// The gap around the text.
    #[serde(default)]
    pub text_gap: Option<f64>,
    /// The size of the arrowheads.
    #[serde(default)]
    pub arrow_size: Option<f64>,
    /// The gap between a point and its extension line.
    #[serde(default)]
    pub extension_offset: Option<f64>,
    /// The length of an extension line past the dimension line.
    #[serde(default)]
    pub extension_beyond: Option<f64>,
    /// The factor of measured lengths, above zero.
    #[serde(default)]
    pub measurement_scale: Option<f64>,
    /// The number of decimals of lengths.
    #[serde(default)]
    #[schemars(range(max = 8))]
    pub precision: Option<u8>,
}

/// The result of `draftbuilder.dimension.style`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionStyleResult {
    /// The style.
    pub id: IdParam,
    /// Whether the command created it.
    pub created: bool,
}

const LABEL: Message = Message {
    message_id: "db-cmd-dimension-style-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-style-description",
};
const SCALE: Message = Message {
    message_id: "db-cmd-dimension-style-scale",
};
const TEXT_HEIGHT: Message = Message {
    message_id: "db-cmd-dimension-style-text-height",
};
const ARROW_SIZE: Message = Message {
    message_id: "db-cmd-dimension-style-arrow-size",
};
const PRECISION: Message = Message {
    message_id: "db-cmd-dimension-style-precision",
};

fn run(ctx: &mut Context<'_>, p: DimensionStyleParams) -> Result<DimensionStyleResult> {
    check_name(&p.name)?;
    let sizes = [
        ("overall_scale", p.overall_scale, true),
        ("text_height", p.text_height, true),
        ("text_gap", p.text_gap, false),
        ("arrow_size", p.arrow_size, false),
        ("extension_offset", p.extension_offset, false),
        ("extension_beyond", p.extension_beyond, false),
        ("measurement_scale", p.measurement_scale, true),
    ];
    for (field, value, positive) in sizes {
        if value.is_some_and(|v| !v.is_finite() || v < 0.0 || (positive && v == 0.0)) {
            return Err(invalid(field));
        }
    }
    if p.precision.is_some_and(|p| p > 8) {
        return Err(invalid("precision"));
    }
    let existing = style_named(ctx.snapshot(), DIM_STYLE, &p.name);
    let id = match existing {
        Some(id) => id,
        None => {
            let mut values = types::defaults(ctx.snapshot().registry(), DIM_STYLE);
            if let Some(slot) = values.get_mut(types::table::NAME) {
                *slot = Some(Value::String(p.name.clone()));
            }
            let id = ctx.new_id();
            // A drawing file gives a dimension without a style this one, so it follows it from now on.
            let plain = if fold(&p.name) == fold(STANDARD) {
                without_style(ctx.snapshot())
            } else {
                Vec::new()
            };
            let txn = ctx.txn()?;
            txn.create(DIM_STYLE, id, Header::default(), values)?;
            for dimension in plain {
                txn.modify(
                    dimension,
                    FieldPath::new("style"),
                    Some(Value::Reference(id)),
                )?;
            }
            id
        }
    };
    let txn = ctx.txn()?;
    for (field, value, _) in sizes {
        if let Some(value) = value {
            txn.modify(id, FieldPath::new(field), Some(Value::F64(value)))?;
        }
    }
    if let Some(precision) = p.precision {
        let value = Value::I64(i64::from(precision));
        txn.modify(id, FieldPath::new("precision"), Some(value))?;
    }
    // A full settings store never fails the command.
    let _ = ctx.set_setting(CURRENT_STYLE, serde_json::json!(p.name));
    Ok(DimensionStyleResult {
        id: IdParam(id),
        created: existing.is_none(),
    })
}

/// The dimensions that name no style.
fn without_style(snapshot: &Snapshot) -> Vec<ObjectId> {
    snapshot
        .iter_type(DIMENSION)
        .into_iter()
        .flatten()
        .filter(|(_, object)| {
            Reader::new(snapshot.registry(), DIMENSION, &object.values)
                .get("style")
                .is_none()
        })
        .map(|(_, object)| object.id)
        .collect()
}

fn number(value: f64, max: Option<f64>, integer: bool) -> (Accept, PromptInput) {
    let accept = Accept::Number {
        dimension: Dimension::NONE,
        min: Some(0.0),
        max,
        integer,
    };
    let default = PromptInput::Number(Quantity::new(value, Dimension::NONE));
    (accept, default)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        let mut prompt = Prompt::new("name", STYLE.message_id, text(1));
        if let Some(serde_json::Value::String(current)) = state.setting(CURRENT_STYLE) {
            prompt = prompt.with_default(PromptInput::Text(current));
        }
        return Ok(Step::Ask(prompt));
    };
    let snapshot = state.snapshot;
    let object = style_named(snapshot, DIM_STYLE, name)
        .and_then(|id| snapshot.resolve(id).ok())
        .and_then(|handle| snapshot.get(handle).ok());
    // The defaults of the prompts are the values of the style, or of a new one.
    let defaults = types::defaults(snapshot.registry(), DIM_STYLE);
    let values = object.map_or(&defaults, |o| &o.values);
    let stored = Reader::new(snapshot.registry(), DIM_STYLE, values);
    let ask = |key: &str, message: Message, (accept, default): (Accept, PromptInput)| {
        Ok(Step::Ask(
            Prompt::new(key, message.message_id, accept).with_default(default),
        ))
    };
    let size = |field: &str| {
        let meters = stored.f64_or(field, 0.0) * meters_per_unit(snapshot);
        (Accept::distance(), PromptInput::Distance(meters))
    };
    let Some(PromptInput::Number(scale)) = state.answer("overall_scale") else {
        let scale = number(stored.f64_or("overall_scale", 1.0), None, false);
        return ask("overall_scale", SCALE, scale);
    };
    let Some(PromptInput::Distance(height)) = state.answer("text_height") else {
        return ask("text_height", TEXT_HEIGHT, size("text_height"));
    };
    let Some(PromptInput::Distance(arrow)) = state.answer("arrow_size") else {
        return ask("arrow_size", ARROW_SIZE, size("arrow_size"));
    };
    let Some(precision) = crate::modify::number_answer(state, "precision") else {
        let decimals = match stored.get("precision") {
            Some(Value::I64(p)) => f64::from(i32::try_from(*p).unwrap_or(2)),
            _ => 2.0,
        };
        return ask("precision", PRECISION, number(decimals, Some(8.0), true));
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the prompt admits whole numbers from 0 to 8"
    )]
    let precision = precision as u8;
    done(serde_json::json!({
        "name": name, "overall_scale": scale.value(), "text_height": from_meters(snapshot, *height),
        "arrow_size": from_meters(snapshot, *arrow), "precision": precision
    }))
}

fn check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("name", PromptInput::Text(name)) => check_name(name),
        ("overall_scale", PromptInput::Number(q)) if q.value() <= 0.0 => {
            Err(invalid("overall_scale"))
        }
        ("text_height", PromptInput::Distance(d)) if *d <= 0.0 => Err(invalid("text_height")),
        ("arrow_size", PromptInput::Distance(d)) if *d < 0.0 => Err(invalid("arrow_size")),
        _ => Ok(()),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.dimension.style", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
