//! STYLE (`draftbuilder.text.style`, typed `STYLE`): creates the text style of a name, or changes
//! the values given of the style that has it. Every text that uses the style follows.

use arc_base::{Dimension, Error, ObjectId, Quantity, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Header, Value};
use arc_draft::style::{MAX_OBLIQUE, TEXT_STYLE};
use arc_draft::types;
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{invalid, style_named, text};
use crate::draw::create::{done, from_meters, machine, meters_per_unit};
use crate::error::{Message, codes};
use crate::fold::fold;
use crate::layer::valid_name;

/// Parameters of `draftbuilder.text.style`. A value left out keeps the style's, or takes the
/// default in a new style.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextStyleParams {
    /// The name, compared without regard to case.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
    /// The font name; empty for the built-in font.
    #[serde(default)]
    pub font: Option<String>,
    /// The fixed height in drawing units; 0 lets each text have its own.
    #[serde(default)]
    pub height: Option<f64>,
    /// The width factor of the characters, above zero.
    #[serde(default)]
    pub width_factor: Option<f64>,
    /// The slant in radians, at most 85 degrees to either side.
    #[serde(default)]
    pub oblique: Option<f64>,
    /// Whether the text is mirrored left to right.
    #[serde(default)]
    pub backwards: Option<bool>,
    /// Whether the text is mirrored top to bottom.
    #[serde(default)]
    pub upside_down: Option<bool>,
}

/// The result of `draftbuilder.text.style`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TextStyleResult {
    /// The style.
    pub id: IdParam,
    /// Whether the command created it.
    pub created: bool,
}

const LABEL: Message = Message {
    message_id: "db-cmd-text-style-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-text-style-description",
};
const FONT: Message = Message {
    message_id: "db-cmd-text-style-font",
};
const HEIGHT: Message = Message {
    message_id: "db-cmd-text-style-height",
};
const WIDTH: Message = Message {
    message_id: "db-cmd-text-style-width",
};
const OBLIQUE: Message = Message {
    message_id: "db-cmd-text-style-oblique",
};

fn height_ok(height: f64) -> bool {
    height.is_finite() && height >= 0.0
}

fn width_ok(factor: f64) -> bool {
    factor.is_finite() && factor > 0.0
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(Error::new(codes::NAME_INVALID).with_detail("name", name))
    }
}

/// The style a drawing file gives an entity that names none.
pub(crate) const STANDARD: &str = "Standard";

/// The style of the type `key` named `name`, made with the defaults of the type when there is none, and
/// whether it was made. The entities of the type `users` have a field `style` for it.
pub(crate) fn named_or_new(
    ctx: &mut Context<'_>,
    key: &str,
    users: &str,
    name: &str,
) -> Result<(ObjectId, bool)> {
    let snapshot = ctx.snapshot().clone();
    if let Some(id) = style_named(&snapshot, key, name) {
        return Ok((id, false));
    }
    let mut values = types::defaults(snapshot.registry(), key);
    if let Some(slot) = values.get_mut(types::table::NAME) {
        *slot = Some(Value::String(name.to_owned()));
    }
    let id = ctx.new_id();
    let txn = ctx.txn()?;
    txn.create(key, id, Header::default(), values)?;
    // A drawing file gives an entity without a style this one, so it follows it from now on.
    if fold(name) == fold(STANDARD) {
        for (_, object) in snapshot.iter_type(users)? {
            let reader = Reader::new(snapshot.registry(), users, &object.values);
            if reader.get("style").is_none() {
                let style = Some(Value::Reference(id));
                txn.modify(object.id, FieldPath::new("style"), style)?;
            }
        }
    }
    Ok((id, true))
}

fn run(ctx: &mut Context<'_>, p: TextStyleParams) -> Result<TextStyleResult> {
    check_name(&p.name)?;
    if !p.height.is_none_or(height_ok) {
        return Err(invalid("height"));
    }
    if !p.width_factor.is_none_or(width_ok) {
        return Err(invalid("width_factor"));
    }
    if !p.oblique.is_none_or(|o| o.abs() <= MAX_OBLIQUE) {
        return Err(invalid("oblique"));
    }
    let existing = style_named(ctx.snapshot(), TEXT_STYLE, &p.name);
    let id = match existing {
        Some(id) => id,
        None => {
            let mut values = types::defaults(ctx.snapshot().registry(), TEXT_STYLE);
            if let Some(slot) = values.get_mut(types::table::NAME) {
                *slot = Some(Value::String(p.name));
            }
            let id = ctx.new_id();
            ctx.txn()?
                .create(TEXT_STYLE, id, Header::default(), values)?;
            id
        }
    };
    let changes = [
        ("font", p.font.map(Value::String)),
        ("height", p.height.map(Value::F64)),
        ("width_factor", p.width_factor.map(Value::F64)),
        ("oblique", p.oblique.map(Value::F64)),
        ("backwards", p.backwards.map(Value::Bool)),
        ("upside_down", p.upside_down.map(Value::Bool)),
    ];
    let txn = ctx.txn()?;
    for (field, value) in changes {
        if value.is_some() {
            txn.modify(id, FieldPath::new(field), value)?;
        }
    }
    Ok(TextStyleResult {
        id: IdParam(id),
        created: existing.is_none(),
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        return Ok(Step::Ask(Prompt::new(
            "name",
            super::STYLE.message_id,
            text(1),
        )));
    };
    let snapshot = state.snapshot;
    let object = style_named(snapshot, TEXT_STYLE, name)
        .and_then(|id| snapshot.resolve(id).ok())
        .and_then(|handle| snapshot.get(handle).ok());
    // The defaults of the prompts are the values of the style, when the drawing has it.
    let stored = object.map(|o| Reader::new(snapshot.registry(), TEXT_STYLE, &o.values));
    let real = |field: &str, default: f64| {
        stored
            .as_ref()
            .map_or(default, |r| r.f64_or(field, default))
    };
    let Some(PromptInput::Text(font)) = state.answer("font") else {
        let font = stored.as_ref().and_then(|r| r.text("font")).unwrap_or("");
        return Ok(Step::Ask(
            Prompt::new("font", FONT.message_id, text(0))
                .with_default(PromptInput::Text(font.to_owned())),
        ));
    };
    let Some(PromptInput::Distance(height)) = state.answer("height") else {
        let height = real("height", 0.0) * meters_per_unit(snapshot);
        return Ok(Step::Ask(
            Prompt::new("height", HEIGHT.message_id, Accept::distance())
                .with_default(PromptInput::Distance(height)),
        ));
    };
    let Some(PromptInput::Number(factor)) = state.answer("width_factor") else {
        let accept = Accept::Number {
            dimension: Dimension::NONE,
            min: None,
            max: None,
            integer: false,
        };
        let factor = Quantity::new(real("width_factor", 1.0), Dimension::NONE);
        return Ok(Step::Ask(
            Prompt::new("width_factor", WIDTH.message_id, accept)
                .with_default(PromptInput::Number(factor)),
        ));
    };
    let Some(PromptInput::Angle(oblique)) = state.answer("oblique") else {
        let accept = Accept::Angle {
            min: Some(-MAX_OBLIQUE),
            max: Some(MAX_OBLIQUE),
        };
        return Ok(Step::Ask(
            Prompt::new("oblique", OBLIQUE.message_id, accept)
                .with_default(PromptInput::Angle(real("oblique", 0.0))),
        ));
    };
    done(serde_json::json!({
        "name": name, "font": font, "height": from_meters(snapshot, *height),
        "width_factor": factor.value(), "oblique": oblique
    }))
}

fn check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "name" => check_name(name),
        PromptInput::Distance(height) if !height_ok(*height) => Err(invalid("height")),
        PromptInput::Number(factor) if !width_ok(factor.value()) => Err(invalid("width_factor")),
        _ => Ok(()),
    }
}

pub(super) fn spec() -> CommandSpec {
    super::spec("draftbuilder.text.style", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, check))
}
