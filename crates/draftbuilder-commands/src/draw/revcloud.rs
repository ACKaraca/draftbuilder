//! REVCLOUD (`draftbuilder.draw.revcloud`, typed `REVCLOUD`): a revision cloud, a polyline of arcs
//! along a rectangle, along a polygon or along an entity, which the cloud then replaces. Each side of the
//! outline, or each segment of a polyline, is divided into equal chords as near to the arc length as the
//! side allows. The arcs of a closed outline bulge outward.

use arc_base::math::Point2;
use arc_base::{Error, Result};
use arc_command::{
    Accept, CommandSpec, Context, IdParam, PointDims, Prompt, PromptInput, PromptState, Step,
};
use arc_draft::text::DEFAULT_HEIGHT;
use arc_draft::types::{ARC, CIRCLE, ELLIPSE, ELLIPTICAL_ARC, LINE, POLYLINE, SPLINE};
use arc_geom::{Curve2, CurveEval, Polyline2, PolylineSegment, PolylineVertex};
use schemars::JsonSchema;
use serde::Deserialize;

use super::create::{
    Created, Creator, OPTION_END, answers, done, from_meters, keyword_of, machine, meters_per_unit,
    option, point_of,
};
use super::geometry::coincident;
use crate::error::{Message, codes};
use crate::settings::remember::{REVCLOUD_ARC, offered, remembering};
use crate::tolerance::drafting;

/// The fewest corners of a polygon.
const MIN_CORNERS: usize = 3;
/// The most corners of an outline and the most arcs of a cloud.
const MAX_ARCS: usize = 10_000;
/// The bulge of the arcs: the tangent of a quarter of their angle, here about 106 degrees.
const BULGE: f64 = 0.5;
/// The arc length offered first, as a multiple of the default text height.
const FIRST_ARC: f64 = 5.0;

/// The outline of a revision cloud.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum RevcloudOutline {
    /// A rectangle.
    Rectangle {
        /// A corner, in drawing units.
        first: [f64; 2],
        /// The opposite corner, in drawing units.
        second: [f64; 2],
    },
    /// A polygon, closed back to its first corner.
    Polygon {
        /// The corners in drawing units, from 3 to 10000.
        points: Vec<[f64; 2]>,
    },
    /// An entity, which the cloud replaces.
    Object {
        /// A line, arc, circle, ellipse, polyline or spline.
        object: IdParam,
    },
}

/// Parameters of `draftbuilder.draw.revcloud`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RevcloudParams {
    /// The outline.
    pub outline: RevcloudOutline,
    /// The distance between the ends of an arc, in drawing units; above zero.
    pub arc_length: f64,
    /// Whether the arcs bulge to the other side.
    #[serde(default)]
    pub reversed: bool,
}

const LABEL: Message = Message {
    message_id: "db-cmd-draw-revcloud-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-draw-revcloud-description",
};
const FIRST: Message = Message {
    message_id: "db-cmd-draw-revcloud-first",
};
const SECOND: Message = Message {
    message_id: "db-cmd-draw-revcloud-second",
};
const CORNER: Message = Message {
    message_id: "db-cmd-draw-revcloud-corner",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-draw-revcloud-object",
};
const ARC_LENGTH: Message = Message {
    message_id: "db-cmd-draw-revcloud-arc-length",
};
const OPTION_POLYGON: Message = Message {
    message_id: "db-cmd-draw-revcloud-option-polygon",
};
const OPTION_OBJECT: Message = Message {
    message_id: "db-cmd-draw-revcloud-option-object",
};
const OPTION_ARC: Message = Message {
    message_id: "db-cmd-draw-revcloud-option-arc",
};

fn invalid(field: &str) -> Error {
    Error::new(codes::VALUE_INVALID).with_detail("field", field)
}

/// The number of arcs along `length`, at least one.
///
/// # Errors
///
/// `db.cmd.limit_exceeded` when the cloud would have more than [`MAX_ARCS`].
fn arcs(length: f64, arc_length: f64) -> Result<u32> {
    let count = (length / arc_length).round().max(1.0);
    #[expect(clippy::cast_precision_loss, reason = "a small constant")]
    if count > MAX_ARCS as f64 {
        return Err(Error::new(codes::LIMIT_EXCEEDED).with_detail("limit", MAX_ARCS.to_string()));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 1 and MAX_ARCS"
    )]
    Ok(count as u32)
}

/// The ends of the arcs along `curve`; a closed curve does not repeat its first point.
fn ends(curve: &Curve2, arc_length: f64) -> Result<Vec<Point2>> {
    let mut out: Vec<Point2> = Vec::new();
    if let Curve2::Polyline(polyline) = curve {
        for segment in polyline.segments() {
            let length = match &segment {
                PolylineSegment::Line(s) => (s.end() - s.start()).norm(),
                PolylineSegment::Arc(a) => a.radius() * a.sweep().abs(),
            };
            let count = arcs(length, arc_length)?;
            if out.len() + count as usize > MAX_ARCS {
                return Err(
                    Error::new(codes::LIMIT_EXCEEDED).with_detail("limit", MAX_ARCS.to_string())
                );
            }
            out.extend(
                (0..count).map(|i| segment.point_at_fraction(f64::from(i) / f64::from(count))),
            );
        }
    } else {
        let tolerance = drafting();
        let total = curve.length(&tolerance)?;
        if !total.is_finite() {
            return Err(Error::new(codes::GEOMETRY_UNSUPPORTED).with_detail("reason", "unbounded"));
        }
        // Three arcs at least, so a closed curve has an inside.
        let count = arcs(total, arc_length)?.max(if curve.is_closed() { 3 } else { 1 });
        for i in 0..count {
            let along = total * f64::from(i) / f64::from(count);
            out.push(curve.point_at(curve.parameter_at_length(along, &tolerance)?));
        }
    }
    if !curve.is_closed() {
        out.extend(curve.end_point());
    }
    out.dedup_by(|b, a| coincident(*a, *b));
    Ok(out)
}

/// Twice the signed area of the polygon, above zero when it runs counterclockwise.
fn turn(points: &[Point2]) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    points
        .windows(2)
        .map(|w| (w[0] - first).perp(&(w[1] - first)))
        .sum()
}

/// The cloud along `outline`.
fn cloud(outline: &Curve2, arc_length: f64, reversed: bool) -> Result<Curve2> {
    if !(arc_length.is_finite() && arc_length > drafting().linear) {
        return Err(invalid("arc_length"));
    }
    let closed = outline.is_closed();
    let points = ends(outline, arc_length)?;
    if points.len() < if closed { 3 } else { 2 } {
        return Err(invalid("outline"));
    }
    // An arc with a positive bulge lies right of its chord: outside a counterclockwise outline.
    let outward = if turn(&points) < 0.0 { -BULGE } else { BULGE };
    let bulge = if reversed { -outward } else { outward };
    let vertices = points
        .into_iter()
        .map(|p| PolylineVertex::new(p, bulge))
        .collect();
    Ok(Curve2::Polyline(Polyline2::new(vertices, closed)?))
}

/// The closed polyline through `corners`.
fn polygon(corners: &[[f64; 2]]) -> Result<Curve2> {
    if !(MIN_CORNERS..=MAX_ARCS).contains(&corners.len())
        || !corners.iter().flatten().all(|v| v.is_finite())
    {
        return Err(invalid("points"));
    }
    let vertices = corners
        .iter()
        .map(|[x, y]| PolylineVertex::new(Point2::new(*x, *y), 0.0))
        .collect();
    Ok(Curve2::Polyline(Polyline2::new(vertices, true)?))
}

fn run(ctx: &mut Context<'_>, p: RevcloudParams) -> Result<Created> {
    let corners = match p.outline {
        RevcloudOutline::Rectangle {
            first: [x0, y0],
            second: [x1, y1],
        } => {
            let linear = drafting().linear;
            if (x1 - x0).abs() <= linear || (y1 - y0).abs() <= linear {
                return Err(invalid("second"));
            }
            vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
        }
        RevcloudOutline::Polygon { points } => points,
        RevcloudOutline::Object {
            object: IdParam(id),
        } => {
            let curve = crate::modify::required_curve(ctx.snapshot(), id)?;
            let cloud = cloud(&curve, p.arc_length, p.reversed)?;
            let ids = crate::modify::replace_with_pieces(ctx, id, &[cloud])?;
            ctx.set_selection_after(ids.clone());
            return Ok(Created {
                ids: ids.into_iter().map(IdParam).collect(),
            });
        }
    };
    let cloud = cloud(&polygon(&corners)?, p.arc_length, p.reversed)?;
    let mut creator = Creator::new(ctx.snapshot())?;
    creator.curve(ctx, &cloud)?;
    Ok(creator.finish(ctx))
}

fn points_of(state: &PromptState<'_>) -> Vec<Point2> {
    answers(state)
        .filter_map(|input| point_of(state, input))
        .collect()
}

fn two() -> Accept {
    Accept::Point {
        dims: PointDims::Two,
    }
}

/// The prompt of the arc length, with the last one as its default.
fn arc_prompt(state: &PromptState<'_>) -> Prompt {
    let first = FIRST_ARC * DEFAULT_HEIGHT * meters_per_unit(state.snapshot);
    offered(
        state,
        REVCLOUD_ARC,
        Prompt::new("arc_length", ARC_LENGTH.message_id, Accept::distance())
            .with_default(PromptInput::Distance(first)),
    )
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let told = |id: &str| answers(state).any(|input| keyword_of(input) == Some(id));
    let arc = match state.answer("arc_length") {
        Some(PromptInput::Distance(meters)) => Some(*meters),
        _ if told("arc") => return Ok(Step::Ask(arc_prompt(state))),
        _ => match arc_prompt(state).default {
            Some(PromptInput::Distance(meters)) => Some(meters),
            _ => None,
        },
    };
    let finish = |outline: serde_json::Value| {
        let arc = arc.map(|meters| from_meters(state.snapshot, meters));
        done(serde_json::json!({"outline": outline, "arc_length": arc}))
    };
    if let Some(PromptInput::Pick(id)) = state.answer("object") {
        return finish(serde_json::json!({"mode": "object", "object": id.to_string()}));
    }
    if told("object") {
        let types = [LINE, ARC, CIRCLE, ELLIPSE, ELLIPTICAL_ARC, POLYLINE, SPLINE];
        let accept = Accept::Pick {
            types: types.iter().map(|t| (*t).to_owned()).collect(),
        };
        return Ok(Step::Ask(Prompt::new("object", OBJECT.message_id, accept)));
    }
    let points = points_of(state);
    let list: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    if told("polygon") {
        if told("end") {
            return finish(serde_json::json!({"mode": "polygon", "points": list}));
        }
        let prompt = Prompt::new("corner", CORNER.message_id, two());
        return Ok(Step::Ask(if list.len() < MIN_CORNERS {
            prompt
        } else {
            prompt
                .or(Accept::keywords([option("end", OPTION_END, None)]))
                .with_default(PromptInput::Keyword("end".to_owned()))
        }));
    }
    match list.as_slice() {
        [] => {
            let mut options = vec![
                option("polygon", OPTION_POLYGON, Some('p')),
                option("object", OPTION_OBJECT, Some('o')),
            ];
            if state.answer("arc_length").is_none() {
                options.push(option("arc", OPTION_ARC, Some('a')));
            }
            Ok(Step::Ask(
                Prompt::new("first", FIRST.message_id, two()).or(Accept::keywords(options)),
            ))
        }
        [_] => Ok(Step::Ask(Prompt::new("second", SECOND.message_id, two()))),
        [first, second, ..] => {
            finish(serde_json::json!({"mode": "rectangle", "first": first, "second": second}))
        }
    }
}

/// Refuses a corner equal to the previous one and an arc length of zero.
fn check(state: &PromptState<'_>, _: &Prompt, input: &PromptInput) -> Result<()> {
    if matches!(input, PromptInput::Distance(meters) if *meters <= 0.0) {
        return Err(invalid("arc_length"));
    }
    if let Some(point) = point_of(state, input)
        && points_of(state)
            .last()
            .is_some_and(|last| coincident(*last, point))
    {
        return Err(Error::new(codes::POINTS_COLLINEAR));
    }
    Ok(())
}

/// The commands of the family.
pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        super::spec(
            "draftbuilder.draw.revcloud",
            LABEL,
            DESCRIPTION,
            remembering(run, |p: &RevcloudParams, unit| {
                vec![(REVCLOUD_ARC, p.arc_length * unit)]
            }),
        )
        .with_prompt(machine(next, check)),
    ]
}
