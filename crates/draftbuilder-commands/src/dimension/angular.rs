//! DIMANGULAR (`draftbuilder.dimension.angular`): the angle of two lines, of an arc, or at a vertex
//! between two points. The position of the dimension arc chooses which of the angles is measured.

use arc_base::Result;
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_draft::dimension::{Key, Kind};
use arc_draft::types;
use arc_geom::Curve2;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{New, Told, add, associate, check, id, on, pick, point, spec, style_of, two};
use crate::draw::create::{Created, Creator, machine, option};
use crate::error::Message;
use crate::modify::{entity_key, required_curve};
use crate::text::invalid;

/// The angle measured.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Angle {
    /// The angle at a vertex between two points.
    Points {
        /// The vertex, in drawing units.
        vertex: [f64; 2],
        /// The first point, in drawing units.
        first: [f64; 2],
        /// The second point, in drawing units.
        second: [f64; 2],
    },
    /// The angle of two lines.
    Lines {
        /// The first line.
        first: IdParam,
        /// The second line.
        second: IdParam,
    },
    /// The angle of an arc.
    Arc {
        /// The arc.
        object: IdParam,
    },
}

/// Parameters of `draftbuilder.dimension.angular`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionAngularParams {
    /// The angle.
    pub angle: Angle,
    /// A point of the dimension arc, in drawing units.
    pub line: [f64; 2],
    /// The text; `{}` or `<>` stands for the measured value.
    #[serde(default)]
    pub text: Option<String>,
    /// The name of a dimension style.
    #[serde(default)]
    pub style: Option<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-dimension-angular-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-angular-description",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-dimension-angular-object",
};
const SECOND_LINE: Message = Message {
    message_id: "db-cmd-dimension-angular-second-line",
};
const VERTEX: Message = Message {
    message_id: "db-cmd-dimension-angular-vertex",
};
const FIRST: Message = Message {
    message_id: "db-cmd-dimension-angular-first",
};
const SECOND: Message = Message {
    message_id: "db-cmd-dimension-angular-second",
};
const OPTION_VERTEX: Message = Message {
    message_id: "db-cmd-dimension-option-vertex",
};

fn run(ctx: &mut Context<'_>, p: DimensionAngularParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let (kind, points) = match p.angle {
        Angle::Points {
            vertex,
            first,
            second,
        } => {
            let points = [
                point("vertex", vertex)?,
                point("first", first)?,
                point("second", second)?,
            ];
            (Kind::AngularPoints, associate(&snapshot, &points)?)
        }
        Angle::Lines { first, second } => {
            let mut points = Vec::new();
            for (IdParam(id), field) in [(first, "first"), (second, "second")] {
                let Curve2::Segment(s) = required_curve(&snapshot, id)? else {
                    return Err(invalid(field));
                };
                points.push(on(id, Key::Start, s.start()));
                points.push(on(id, Key::End, s.end()));
            }
            (Kind::AngularLines, points)
        }
        Angle::Arc { object } => {
            let curve = required_curve(&snapshot, object.0)?;
            let (Curve2::Arc(arc), Some(start), Some(end)) =
                (&curve, curve.start_point(), curve.end_point())
            else {
                return Err(invalid("object"));
            };
            let points = vec![
                on(object.0, Key::Center, arc.center()),
                on(object.0, Key::Start, start),
                on(object.0, Key::End, end),
            ];
            // The drawing format has no dimension of an arc's angle; it has the three points.
            (Kind::AngularPoints, points)
        }
    };
    let new = New {
        kind,
        points,
        line: point("line", p.line)?,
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
    let ask = |key: &str, message: Message, accept: Accept| {
        Ok(Step::Ask(Prompt::new(key, message.message_id, accept)))
    };
    let (angle, line) = match told.picks.as_slice() {
        [] if told.keywords.is_empty() => {
            return Ok(Step::Ask(
                Prompt::new(
                    "object",
                    OBJECT.message_id,
                    pick(&[types::LINE, types::ARC]),
                )
                .or(Accept::keywords([option(
                    "vertex",
                    OPTION_VERTEX,
                    Some('v'),
                )]))
                .with_default(PromptInput::Keyword("vertex".to_owned())),
            ));
        }
        [] => match told.points.as_slice() {
            [] => return ask("vertex", VERTEX, two()),
            [_] => return ask("first", FIRST, two()),
            [_, _] => return ask("second", SECOND, two()),
            [vertex, first, second, rest @ ..] => (
                serde_json::json!({
                    "mode": "points", "vertex": [vertex.x, vertex.y],
                    "first": [first.x, first.y], "second": [second.x, second.y]
                }),
                rest.first(),
            ),
        },
        [object] if entity_key(state.snapshot, *object)? == types::LINE => {
            return ask("second_line", SECOND_LINE, pick(&[types::LINE]));
        }
        [object] => (
            serde_json::json!({"mode": "arc", "object": id(*object)}),
            told.points.first(),
        ),
        [first, second, ..] => (
            serde_json::json!({"mode": "lines", "first": id(*first), "second": id(*second)}),
            told.points.first(),
        ),
    };
    match line {
        None => Ok(Told::line_prompt([])),
        Some(line) => told.finish(*line, serde_json::json!({"angle": angle})),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.dimension.angular", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
