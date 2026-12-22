//! DIMLINEAR (`draftbuilder.dimension.linear`) and DIMALIGNED (`draftbuilder.dimension.aligned`):
//! the distance of two points, or of the ends of a line or an arc, along a direction or along the
//! points themselves.

use arc_base::Result;
use arc_base::math::Point2;
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_draft::dimension::{DefinitionPoint, Key, Kind};
use arc_draft::types;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{New, Told, add, associate, check, id, on, pick, point, spec, style_of, two};
use crate::draw::create::{Created, Creator, OPTION_HORIZONTAL, OPTION_VERTICAL, machine, option};
use crate::error::Message;
use crate::modify::required_curve;
use crate::text::{check_finite, invalid};

/// What a linear or an aligned dimension measures.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Measured {
    /// The distance of two points.
    Points {
        /// The first point, in drawing units.
        first: [f64; 2],
        /// The second point, in drawing units.
        second: [f64; 2],
    },
    /// The distance of the ends of a line or an arc.
    Object {
        /// The line or arc.
        object: IdParam,
    },
}

/// Parameters of `draftbuilder.dimension.linear`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionLinearParams {
    /// What is measured.
    pub measured: Measured,
    /// A point of the dimension line, in drawing units.
    pub line: [f64; 2],
    /// The direction measured along, in radians: 0 horizontal, a quarter turn vertical. Absent takes
    /// one of the two from the side of the points on which `line` lies.
    #[serde(default)]
    pub rotation: Option<f64>,
    /// The text; `{}` or `<>` stands for the measured value.
    #[serde(default)]
    pub text: Option<String>,
    /// The name of a dimension style.
    #[serde(default)]
    pub style: Option<String>,
}

/// Parameters of `draftbuilder.dimension.aligned`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionAlignedParams {
    /// What is measured.
    pub measured: Measured,
    /// A point of the dimension line, in drawing units.
    pub line: [f64; 2],
    /// The text; `{}` or `<>` stands for the measured value.
    #[serde(default)]
    pub text: Option<String>,
    /// The name of a dimension style.
    #[serde(default)]
    pub style: Option<String>,
}

const LINEAR_LABEL: Message = Message {
    message_id: "db-cmd-dimension-linear-label",
};
const LINEAR_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-linear-description",
};
const ALIGNED_LABEL: Message = Message {
    message_id: "db-cmd-dimension-aligned-label",
};
const ALIGNED_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-aligned-description",
};
const FIRST: Message = Message {
    message_id: "db-cmd-dimension-first",
};
const SECOND: Message = Message {
    message_id: "db-cmd-dimension-second",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-dimension-object",
};
pub(super) const ROTATION: Message = Message {
    message_id: "db-cmd-dimension-rotation",
};
const OPTION_OBJECT: Message = Message {
    message_id: "db-cmd-dimension-option-object",
};
const OPTION_ROTATED: Message = Message {
    message_id: "db-cmd-dimension-option-rotated",
};

/// The two definition points.
fn ends(ctx: &Context<'_>, measured: &Measured) -> Result<Vec<DefinitionPoint>> {
    let snapshot = ctx.snapshot();
    match measured {
        Measured::Points { first, second } => associate(
            snapshot,
            &[point("first", *first)?, point("second", *second)?],
        ),
        Measured::Object { object } => {
            let curve = required_curve(snapshot, object.0)?;
            match (curve.start_point(), curve.end_point()) {
                (Some(start), Some(end)) if !curve.is_closed() => Ok(vec![
                    on(object.0, Key::Start, start),
                    on(object.0, Key::End, end),
                ]),
                _ => Err(invalid("object")),
            }
        }
    }
}

/// The direction a dimension line at `line` asks for: vertical when it lies farther beside the points
/// than above or below them, else horizontal.
fn direction(first: Point2, second: Point2, line: Point2) -> f64 {
    let beyond = |a: f64, b: f64, v: f64| (a.min(b) - v).max(v - a.max(b)).max(0.0);
    if beyond(first.x, second.x, line.x) > beyond(first.y, second.y, line.y) {
        std::f64::consts::FRAC_PI_2
    } else {
        0.0
    }
}

fn linear(ctx: &mut Context<'_>, p: DimensionLinearParams) -> Result<Created> {
    let points = ends(ctx, &p.measured)?;
    let line = point("line", p.line)?;
    let rotation = p
        .rotation
        .unwrap_or_else(|| direction(points[0].position, points[1].position, line));
    check_finite("rotation", &[rotation])?;
    let style = style_of(ctx.snapshot(), p.style.as_deref())?;
    let mut creator = Creator::new(ctx.snapshot())?;
    let new = New {
        kind: Kind::Linear,
        points,
        line,
        rotation,
        text: p.text,
        style,
    };
    add(ctx, &mut creator, new)?;
    Ok(creator.finish(ctx))
}

fn aligned(ctx: &mut Context<'_>, p: DimensionAlignedParams) -> Result<Created> {
    let new = New {
        kind: Kind::Aligned,
        points: ends(ctx, &p.measured)?,
        line: point("line", p.line)?,
        rotation: 0.0,
        text: p.text,
        style: style_of(ctx.snapshot(), p.style.as_deref())?,
    };
    let mut creator = Creator::new(ctx.snapshot())?;
    add(ctx, &mut creator, new)?;
    Ok(creator.finish(ctx))
}

fn next(state: &PromptState<'_>, is_linear: bool) -> Result<Step> {
    let told = Told::new(state);
    if let Some(prompt) = told.option_prompt() {
        return Ok(Step::Ask(prompt));
    }
    let by_object = told.keywords.iter().any(|k| k == "object");
    if by_object && told.picks.is_empty() {
        let types = pick(&[types::LINE, types::ARC]);
        return Ok(Step::Ask(Prompt::new("object", OBJECT.message_id, types)));
    }
    let (measured, line) = if let Some(object) = told.picks.first() {
        let measured = serde_json::json!({"mode": "object", "object": id(*object)});
        (measured, told.points.first())
    } else {
        match told.points.as_slice() {
            [] => {
                let by_object = option("object", OPTION_OBJECT, Some('o'));
                return Ok(Step::Ask(
                    Prompt::new("first", FIRST.message_id, two())
                        .or(Accept::keywords([by_object]))
                        .with_default(PromptInput::Keyword("object".to_owned())),
                ));
            }
            [_] => return Ok(Step::Ask(Prompt::new("second", SECOND.message_id, two()))),
            [first, second, rest @ ..] => {
                let measured = serde_json::json!({
                    "mode": "points", "first": [first.x, first.y], "second": [second.x, second.y]
                });
                (measured, rest.first())
            }
        }
    };
    let Some(line) = line else {
        let directions = is_linear.then(|| {
            [
                option("horizontal", OPTION_HORIZONTAL, Some('h')),
                option("vertical", OPTION_VERTICAL, Some('v')),
                option("rotated", OPTION_ROTATED, Some('r')),
            ]
        });
        return Ok(Told::line_prompt(directions.into_iter().flatten()));
    };
    let mut values = serde_json::json!({"measured": measured});
    if is_linear {
        // The direction told last decides.
        let last = state.answers.iter().rev().find_map(|a| match &a.input {
            PromptInput::Angle(radians) => Some(*radians),
            PromptInput::Keyword(k) if k == "horizontal" => Some(0.0),
            PromptInput::Keyword(k) if k == "vertical" => Some(std::f64::consts::FRAC_PI_2),
            _ => None,
        });
        values["rotation"] = serde_json::json!(last);
    }
    told.finish(*line, values)
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.dimension.linear",
            LINEAR_LABEL,
            LINEAR_DESCRIPTION,
            linear,
        )
        .with_prompt(machine(|state| next(state, true), check)),
        spec(
            "draftbuilder.dimension.aligned",
            ALIGNED_LABEL,
            ALIGNED_DESCRIPTION,
            aligned,
        )
        .with_prompt(machine(|state| next(state, false), check)),
    ]
}
