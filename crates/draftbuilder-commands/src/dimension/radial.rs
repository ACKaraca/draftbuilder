//! DIMRADIUS (`draftbuilder.dimension.radius`) and DIMDIAMETER (`draftbuilder.dimension.diameter`):
//! the radius or the diameter of a circle or an arc. The dimension line runs toward its position.

use arc_base::Result;
use arc_command::{CommandSpec, Context, IdParam, Prompt, PromptState, Step};
use arc_draft::dimension::{DefinitionPoint, Key, Kind};
use arc_draft::types;
use arc_geom::{Curve2, CurveProject};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{New, Told, add, check, id, on, pick, point, spec, style_of};
use crate::draw::create::{Created, Creator, machine};
use crate::error::Message;
use crate::modify::required_curve;
use crate::text::invalid;
use crate::tolerance::drafting;

/// Parameters of `draftbuilder.dimension.radius` and `draftbuilder.dimension.diameter`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionRadialParams {
    /// The circle or arc.
    pub object: IdParam,
    /// The position of the text, in drawing units; the dimension meets the curve toward it.
    pub line: [f64; 2],
    /// The text; `{}` or `<>` stands for the measured value.
    #[serde(default)]
    pub text: Option<String>,
    /// The name of a dimension style.
    #[serde(default)]
    pub style: Option<String>,
}

const RADIUS_LABEL: Message = Message {
    message_id: "db-cmd-dimension-radius-label",
};
const RADIUS_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-radius-description",
};
const DIAMETER_LABEL: Message = Message {
    message_id: "db-cmd-dimension-diameter-label",
};
const DIAMETER_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-diameter-description",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-dimension-radial-object",
};

fn run(ctx: &mut Context<'_>, p: DimensionRadialParams, kind: Kind) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let curve = required_curve(&snapshot, p.object.0)?;
    let center = match &curve {
        Curve2::Circle(c) => c.center(),
        Curve2::Arc(a) => a.center(),
        _ => return Err(invalid("object")),
    };
    let line = point("line", p.line)?;
    let met = curve.closest_point(line, &drafting())?;
    let points = vec![
        on(p.object.0, Key::Center, center),
        DefinitionPoint {
            parameter: met.parameter,
            ..on(p.object.0, Key::Parameter, met.point)
        },
    ];
    let new = New {
        kind,
        points,
        line,
        rotation: 0.0,
        text: p.text,
        style: style_of(&snapshot, p.style.as_deref())?,
    };
    let mut creator = Creator::new(&snapshot)?;
    add(ctx, &mut creator, new)?;
    Ok(creator.finish(ctx))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let told = Told::new(state);
    if let Some(prompt) = told.option_prompt() {
        return Ok(Step::Ask(prompt));
    }
    let Some(object) = told.picks.first() else {
        let types = pick(&[types::CIRCLE, types::ARC]);
        return Ok(Step::Ask(Prompt::new("object", OBJECT.message_id, types)));
    };
    match told.points.first() {
        None => Ok(Told::line_prompt([])),
        Some(line) => told.finish(*line, serde_json::json!({"object": id(*object)})),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.dimension.radius",
            RADIUS_LABEL,
            RADIUS_DESCRIPTION,
            |ctx, p| run(ctx, p, Kind::Radial),
        )
        .with_prompt(machine(next, check)),
        spec(
            "draftbuilder.dimension.diameter",
            DIAMETER_LABEL,
            DIAMETER_DESCRIPTION,
            |ctx, p| run(ctx, p, Kind::Diameter),
        )
        .with_prompt(machine(next, check)),
    ]
}
