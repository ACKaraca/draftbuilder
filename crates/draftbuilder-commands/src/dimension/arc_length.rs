//! DIMARC (`draftbuilder.dimension.arc_length`): the length of an arc, or of an arc segment of a polyline.

use arc_base::Result;
use arc_base::math::Point2;
use arc_command::{CommandSpec, Context, IdParam, Prompt, PromptState, Step};
use arc_draft::dimension::{DefinitionPoint, Key, Kind};
use arc_draft::types;
use arc_geom::{Curve2, CurveProject, PolylineSegment};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{New, Told, add, check, id, on, pick, point, spec, style_of};
use crate::draw::create::{Created, Creator, machine};
use crate::error::Message;
use crate::modify::required_curve;
use crate::text::invalid;
use crate::tolerance::drafting;

/// Parameters of `draftbuilder.dimension.arc_length`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionArcLengthParams {
    /// The arc or the polyline. Of a polyline, the arc segment nearest to `line` is measured, and the
    /// dimension does not follow it.
    pub object: IdParam,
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
    message_id: "db-cmd-dimension-arc-length-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-arc-length-description",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-dimension-arc-length-object",
};

/// The center and the two ends of an arc, counterclockwise from the first end to the second.
fn points(
    sweep: f64,
    mut ends: [DefinitionPoint; 2],
    center: DefinitionPoint,
) -> Vec<DefinitionPoint> {
    if sweep < 0.0 {
        ends.reverse();
    }
    let [start, end] = ends;
    vec![center, start, end]
}

fn run(ctx: &mut Context<'_>, p: DimensionArcLengthParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let object = p.object.0;
    let curve = required_curve(&snapshot, object)?;
    let line = point("line", p.line)?;
    let points = match &curve {
        Curve2::Arc(arc) => points(
            arc.sweep(),
            [
                on(
                    object,
                    Key::Start,
                    curve.point_at(curve.parameter_range().0),
                ),
                on(object, Key::End, curve.point_at(curve.parameter_range().1)),
            ],
            on(object, Key::Center, arc.center()),
        ),
        Curve2::Polyline(polyline) => {
            let mut nearest: Option<(f64, PolylineSegment, Point2, f64)> = None;
            for segment in polyline.segments() {
                let PolylineSegment::Arc(arc) = &segment else {
                    continue;
                };
                let (center, sweep) = (arc.center(), arc.sweep());
                let met = Curve2::Arc(*arc).closest_point(line, &drafting())?;
                let distance = (met.point - line).norm();
                if nearest.as_ref().is_none_or(|(d, ..)| distance < *d) {
                    nearest = Some((distance, segment, center, sweep));
                }
            }
            let (_, segment, center, sweep) = nearest.ok_or_else(|| invalid("object"))?;
            // A polyline has no center that a dimension can refer to, and ends that followed it
            // around a center that stays would measure another arc.
            points(
                sweep,
                [0.0, 1.0].map(|f| DefinitionPoint::free(segment.point_at_fraction(f))),
                DefinitionPoint::free(center),
            )
        }
        _ => return Err(invalid("object")),
    };
    let new = New {
        kind: Kind::ArcLength,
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
        let types = pick(&[types::ARC, types::POLYLINE]);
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
        spec("draftbuilder.dimension.arc_length", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
