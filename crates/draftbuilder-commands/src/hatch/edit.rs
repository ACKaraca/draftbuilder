//! HATCHEDIT (`draftbuilder.hatch.edit`): changes the pattern, scale, angle, origin or treatment of
//! nested areas of hatches, and frees hatches from their boundary.

use arc_base::Result;
use arc_base::math::Point2;
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Value};
use arc_draft::hatch::HATCH;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Fill, Island, Told, check_numbers, check_option, fill_fields, option_prompt, options,
    refer_boundary, spec,
};
use crate::draw::create::{OPTION_END, done, machine, option};
use crate::error::Message;
use crate::modify::transform::Changed;
use crate::modify::{entities, entity_key, refuse_locked, selection_answer};
use crate::text::{check_finite, invalid};

/// Parameters of `draftbuilder.hatch.edit`. A value left out keeps the one the hatch has.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HatchEditParams {
    /// The hatches.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// What fills them.
    #[serde(default)]
    pub fill: Option<Fill>,
    /// The scale of the pattern, above zero.
    #[serde(default)]
    pub scale: Option<f64>,
    /// The angle of the pattern in radians.
    #[serde(default)]
    pub angle: Option<f64>,
    /// The point the pattern starts at, in drawing units.
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    /// What nested areas become.
    #[serde(default)]
    pub island: Option<Island>,
    /// Whether the hatches stop following their boundary and keep the shape they have now.
    #[serde(default)]
    pub detach: bool,
}

const LABEL: Message = Message {
    message_id: "db-cmd-hatch-edit-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-hatch-edit-description",
};
const HATCHES: Message = Message {
    message_id: "db-cmd-hatch-edit-objects",
};
const CHANGE: Message = Message {
    message_id: "db-cmd-hatch-edit-change",
};
const OPTION_DETACH: Message = Message {
    message_id: "db-cmd-hatch-option-detach",
};

fn run(ctx: &mut Context<'_>, p: HatchEditParams) -> Result<Changed> {
    check_numbers(p.scale, p.angle)?;
    let ids = entities(ctx.snapshot(), ctx.limits(), &p.objects)?;
    refuse_locked(ctx.snapshot(), &ids)?;
    for id in &ids {
        if entity_key(ctx.snapshot(), *id)? != HATCH {
            return Err(invalid("objects"));
        }
    }
    let mut changes: Vec<(&str, Option<Value>)> = Vec::new();
    if let Some(fill) = &p.fill {
        changes.extend(fill_fields(ctx, fill)?);
    }
    changes.extend(p.scale.map(|v| ("scale", Some(Value::F64(v)))));
    changes.extend(p.angle.map(|v| ("angle", Some(Value::F64(v)))));
    if let Some(origin) = p.origin {
        check_finite("origin", &origin)?;
        let origin = Point2::new(origin[0], origin[1]);
        changes.push(("origin", Some(Value::Point2(origin))));
    }
    changes.extend(p.island.map(|v| ("island", Some(Value::Enum(v as u32)))));
    for id in &ids {
        for (name, value) in &changes {
            ctx.txn()?
                .modify(*id, FieldPath::new(*name), value.clone())?;
        }
        if p.detach {
            refer_boundary(ctx, *id, *id, |_| None)?;
        }
    }
    ctx.set_selection(ids.clone())?;
    Ok(Changed {
        objects: ids.into_iter().map(IdParam).collect(),
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(objects) = selection_answer(state, "objects") else {
        let hatches = Accept::Selection {
            min: 1,
            max: None,
            types: vec![HATCH.to_owned()],
        };
        return Ok(Step::Ask(Prompt::new(
            "objects",
            HATCHES.message_id,
            hatches,
        )));
    };
    if let Some(prompt) = option_prompt(state) {
        return Ok(Step::Ask(prompt));
    }
    let chosen = |word: &str| {
        let is = |a: &arc_command::Answer| matches!(&a.input, PromptInput::Keyword(k) if a.key == "change" && k == word);
        state.answers.iter().any(is)
    };
    if !chosen("end") {
        let mut words = options();
        words.push(option("detach", OPTION_DETACH, Some('d')));
        words.push(option("end", OPTION_END, None));
        return Ok(Step::Ask(
            Prompt::new("change", CHANGE.message_id, Accept::keywords(words))
                .with_default(PromptInput::Keyword("end".to_owned())),
        ));
    }
    let told = Told::new(state);
    done(serde_json::json!({
        "objects": objects, "fill": told.fill, "scale": told.scale, "angle": told.angle,
        "island": told.island, "detach": chosen("detach")
    }))
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.hatch.edit", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check_option)),
    ]
}
