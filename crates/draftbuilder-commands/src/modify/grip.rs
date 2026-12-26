//! Grips: the control points of the selected entities, and `draftbuilder.modify.grip` (typed `GRIP`),
//! which moves one of them. The window shows the grips of the selection and starts the command when
//! one is clicked; every selected entity with a grip at that point changes:
//!
//! - an end of a line, a vertex of a polyline and a control point of a spline move alone;
//! - an end or the middle of an arc moves, and the arc goes through its three points;
//! - a quadrant of a circle sets the radius, an axis end of an ellipse the length of that axis;
//! - the middle of a line, a center, and the position of a point, a text or a block move the entity;
//! - a free definition point, the dimension line and the placed text of a dimension move alone;
//! - an arrow tip, a corner of a line and the content of a multi-leader move alone.

use arc_base::math::{Point2, Vector2};
use arc_base::{Error, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Prompt, PromptState, Step};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::dimension::{DIMENSION, DefinitionPoint, points_of, resolve_definition_point};
use arc_draft::image::{IMAGE, Placed};
use arc_draft::leader::MULTILEADER;
use arc_draft_dxf::fields::Reader;
use arc_geom::{Arc2, Circle2, Curve2, Ellipse2, Nurbs2, Polyline2, Segment2};
use schemars::JsonSchema;
use serde::Deserialize;

use super::transform::{Changed, transform_entities, translation};
use super::{curve_of, entity_key, refuse_locked, replace_geometry};
use crate::draw::geometry::arc_through;
use crate::error::{Message, codes};
use crate::leader::{leaders_of, leaders_value};
use crate::tolerance::drafting;

/// The command that moves a grip.
pub const GRIP: &str = "draftbuilder.modify.grip";

/// The most entities whose grips are shown: a larger selection shows none and stays fast.
// shortcut: a fixed count, make it a setting when someone needs another one.
pub const MAX_ENTITIES: usize = 100;
/// The most grips shown.
const MAX_GRIPS: usize = 2000;
/// The points that draw the result of a grip for each full turn or span of a curve.
const PREVIEW_STEPS: usize = 64;

/// What a grip changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The whole entity moves.
    Whole,
    /// The start of a line or an arc.
    Start,
    /// The end of a line or an arc.
    End,
    /// The middle of an arc.
    Middle,
    /// A vertex of a polyline or a control point of a spline.
    Vertex(usize),
    /// The radius of a circle.
    Radius,
    /// The major axis of an ellipse.
    Major,
    /// The minor axis of an ellipse.
    Minor,
    /// A definition point of a dimension.
    Definition(usize),
    /// A point of a line of a multi-leader: the line and the point.
    Leader(usize, usize),
    /// A point field of a dimension or of a multi-leader.
    Field(&'static str),
}

/// The grips of a curve.
fn curve_grips(curve: &Curve2) -> Vec<(Point2, Part)> {
    let around = |c: Point2, v: Vector2, part| [(c + v, part), (c - v, part)];
    match curve {
        Curve2::Segment(s) => vec![
            (s.start(), Part::Start),
            (s.end(), Part::End),
            (s.start() + (s.end() - s.start()) * 0.5, Part::Whole),
        ],
        Curve2::Arc(a) => {
            let at = |t: f64| {
                let angle = a.start_angle() + t * a.sweep();
                a.center() + Vector2::new(angle.cos(), angle.sin()) * a.radius()
            };
            vec![
                (at(0.0), Part::Start),
                (at(1.0), Part::End),
                (at(0.5), Part::Middle),
                (a.center(), Part::Whole),
            ]
        }
        Curve2::Circle(c) => {
            let mut grips = vec![(c.center(), Part::Whole)];
            for axis in [Vector2::x(), Vector2::y()] {
                grips.extend(around(c.center(), axis * c.radius(), Part::Radius));
            }
            grips
        }
        Curve2::Ellipse(e) => {
            let mut grips = vec![(e.center(), Part::Whole)];
            grips.extend(around(e.center(), e.major_axis(), Part::Major));
            grips.extend(around(e.center(), e.minor_axis(), Part::Minor));
            grips
        }
        Curve2::EllipticalArc(a) => vec![(a.ellipse().center(), Part::Whole)],
        Curve2::Polyline(p) => p
            .vertices()
            .iter()
            .enumerate()
            .map(|(i, v)| (v.point, Part::Vertex(i)))
            .collect(),
        Curve2::Nurbs(n) => n
            .control_points()
            .iter()
            .enumerate()
            .map(|(i, p)| (*p, Part::Vertex(i)))
            .collect(),
        Curve2::Ray(r) => vec![(r.origin(), Part::Whole)],
        Curve2::Line(l) => vec![(l.point_at(0.0), Part::Whole)],
    }
}

/// The grips of the entity `id`: its control points and what each changes.
fn parts(snapshot: &Snapshot, id: ObjectId) -> Result<Vec<(Point2, Part)>> {
    if let Some(curve) = curve_of(snapshot, id)? {
        return Ok(curve_grips(&curve));
    }
    let key = entity_key(snapshot, id)?;
    let object = snapshot.get(snapshot.resolve(id)?)?;
    if key == IMAGE {
        let image = Placed::from_values(&object.values)?;
        let corners = image.boundary.vertices().iter();
        return Ok(corners.map(|v| (v.point, Part::Whole)).collect());
    }
    let reader = Reader::new(snapshot.registry(), &key, &object.values);
    let point = |name: &str| match reader.get(name) {
        Some(Value::Point2(p)) => Some(*p),
        _ => None,
    };
    if key == DIMENSION {
        let mut grips = Vec::new();
        for (i, p) in points_of(&object.values).iter().enumerate() {
            // A point on geometry follows the geometry; it has no grip of its own.
            if resolve_definition_point(snapshot, p)?.is_none() {
                grips.push((p.position, Part::Definition(i)));
            }
        }
        for name in ["line_position", "text_position"] {
            grips.extend(point(name).map(|p| (p, Part::Field(name))));
        }
        return Ok(grips);
    }
    if key == MULTILEADER {
        let mut grips = Vec::new();
        for (line, points) in leaders_of(&object.values).iter().enumerate() {
            let points = points.iter().enumerate();
            grips.extend(points.map(|(i, p)| (*p, Part::Leader(line, i))));
        }
        grips.extend(point("position").map(|p| (p, Part::Field("position"))));
        return Ok(grips);
    }
    Ok(point("position")
        .map(|p| (p, Part::Whole))
        .into_iter()
        .collect())
}

/// The grips of the entities `ids`, in drawing units, one for each place. An entity on a locked layer
/// has none, and neither has a selection of more than [`MAX_ENTITIES`].
#[must_use]
pub fn grips(snapshot: &Snapshot, ids: &[ObjectId]) -> Vec<[f64; 2]> {
    if ids.len() > MAX_ENTITIES {
        return Vec::new();
    }
    let mut out: Vec<[f64; 2]> = ids
        .iter()
        .filter(|id| arc_draft::lock::check_entity(snapshot, **id).is_ok())
        .filter_map(|id| parts(snapshot, *id).ok())
        .flatten()
        .map(|(p, _)| [p.x, p.y])
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .take(MAX_GRIPS)
        .collect();
    out.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    out.dedup();
    out
}

/// The parts of `id` with a grip at `at`; only the whole entity when one of them moves it.
fn held(snapshot: &Snapshot, id: ObjectId, at: Point2) -> Result<Vec<Part>> {
    // The grip was in meters on its way through the prompt.
    let near = drafting().linear / crate::draw::create::meters_per_unit(snapshot);
    let found: Vec<Part> = parts(snapshot, id)?
        .into_iter()
        .filter(|(p, _)| (p - at).norm() <= near)
        .map(|(_, part)| part)
        .collect();
    if found.contains(&Part::Whole) {
        return Ok(vec![Part::Whole]);
    }
    Ok(found)
}

/// `curve` after its grip `part` moved to `to`; `None` when the part moves the entity as a whole.
fn edited(curve: &Curve2, part: Part, to: Point2) -> Result<Option<Curve2>> {
    let refused = || Error::new(codes::VALUE_INVALID).with_detail("field", "to");
    Ok(Some(match (curve, part) {
        (Curve2::Segment(s), Part::Start) => Curve2::Segment(Segment2::new(to, s.end())?),
        (Curve2::Segment(s), Part::End) => Curve2::Segment(Segment2::new(s.start(), to)?),
        (Curve2::Arc(a), Part::Start | Part::End | Part::Middle) => {
            let mut points = curve_grips(curve).into_iter().map(|(p, _)| p);
            let (Some(start), Some(end), Some(middle)) =
                (points.next(), points.next(), points.next())
            else {
                return Err(refused());
            };
            let arc: Arc2 = match part {
                Part::Start => arc_through(to, middle, end)?,
                Part::End => arc_through(start, middle, to)?,
                _ => arc_through(start, to, end)?,
            };
            // The middle may cross to the other side of the chord; an end may not turn the arc over.
            if part != Part::Middle && arc.sweep().signum() != a.sweep().signum() {
                return Err(refused());
            }
            Curve2::Arc(arc)
        }
        (Curve2::Circle(c), Part::Radius) => {
            Curve2::Circle(Circle2::new(c.center(), (to - c.center()).norm())?)
        }
        (Curve2::Ellipse(e), Part::Major | Part::Minor) => {
            let length = (to - e.center()).norm();
            let (major, minor) = match part {
                Part::Major => (length, e.minor_axis().norm()),
                _ => (e.major_axis().norm(), length),
            };
            let along = e.major_axis() / e.major_axis().norm();
            // The longer axis is the major one.
            let (axis, ratio) = if major >= minor {
                (along * major, minor / major)
            } else {
                (Vector2::new(-along.y, along.x) * minor, major / minor)
            };
            Curve2::Ellipse(Ellipse2::new(e.center(), axis, ratio)?)
        }
        (Curve2::Polyline(p), Part::Vertex(i)) => {
            let mut vertices = p.vertices().to_vec();
            vertices.get_mut(i).ok_or_else(refused)?.point = to;
            Curve2::Polyline(Polyline2::new(vertices, p.is_closed())?)
        }
        (Curve2::Nurbs(n), Part::Vertex(i)) => {
            let mut points = n.control_points().to_vec();
            *points.get_mut(i).ok_or_else(refused)? = to;
            Curve2::Nurbs(Nurbs2::new(
                n.degree(),
                n.knots().to_vec(),
                points,
                n.weights().to_vec(),
            )?)
        }
        _ => return Ok(None),
    }))
}

/// The points that draw `curve`.
#[allow(clippy::cast_precision_loss, reason = "a small count")]
pub(crate) fn drawn(curve: &Curve2) -> Vec<[f64; 2]> {
    let range = curve.parameter_range();
    let steps = match curve {
        Curve2::Segment(_) => 1,
        Curve2::Polyline(p) => {
            if p.vertices().iter().all(|v| v.bulge == 0.0) {
                let mut points: Vec<[f64; 2]> = p
                    .vertices()
                    .iter()
                    .map(|v| [v.point.x, v.point.y])
                    .collect();
                if p.is_closed() {
                    points.extend(points.first().copied());
                }
                return points;
            }
            PREVIEW_STEPS * p.vertices().len().min(MAX_ENTITIES)
        }
        _ => PREVIEW_STEPS,
    };
    if !(range.0.is_finite() && range.1.is_finite()) {
        return Vec::new();
    }
    (0..=steps)
        .map(|i| {
            let t = range.0 + (range.1 - range.0) * (i as f64 / steps as f64);
            let p = curve.point_at(t);
            [p.x, p.y]
        })
        .collect()
}

/// What the preview draws for the entity `id`: its curve, or the edge of an image.
fn outline(snapshot: &Snapshot, id: ObjectId) -> Option<Curve2> {
    if entity_key(snapshot, id).ok()? != IMAGE {
        return curve_of(snapshot, id).ok()?;
    }
    let object = snapshot.get(snapshot.resolve(id).ok()?).ok()?;
    let image = Placed::from_values(&object.values).ok()?;
    Some(Curve2::Polyline(image.boundary))
}

/// The paths, in drawing units, that show the entities `ids` after their grip at `at` moved to `to`. An
/// entity without a curve shows none.
#[must_use]
pub fn preview(
    snapshot: &Snapshot,
    ids: &[ObjectId],
    at: [f64; 2],
    to: [f64; 2],
) -> Vec<Vec<[f64; 2]>> {
    let (at, to) = (Point2::new(at[0], at[1]), Point2::new(to[0], to[1]));
    let mut paths = Vec::new();
    for id in ids.iter().take(MAX_ENTITIES) {
        let (Some(mut curve), Ok(parts)) = (outline(snapshot, *id), held(snapshot, *id, at)) else {
            continue;
        };
        if parts == [Part::Whole] {
            let d = to - at;
            let moved = drawn(&curve).into_iter().map(|p| [p[0] + d.x, p[1] + d.y]);
            paths.push(moved.collect());
            continue;
        }
        let mut changed = false;
        for part in parts {
            if let Ok(Some(new)) = edited(&curve, part, to) {
                curve = new;
                changed = true;
            }
        }
        if changed {
            paths.push(drawn(&curve));
        }
    }
    paths
}

/// Parameters of `draftbuilder.modify.grip`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GripParams {
    /// The entities whose grips move.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The grip, in drawing units: a control point of at least one of the entities.
    pub grip: [f64; 2],
    /// Where the grip moves, in drawing units.
    pub to: [f64; 2],
}

const LABEL: Message = Message {
    message_id: "db-cmd-modify-grip-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-modify-grip-description",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-modify-grip-objects",
};
const AT: Message = Message {
    message_id: "db-cmd-modify-grip-at",
};
const TO: Message = Message {
    message_id: "db-cmd-modify-grip-to",
};

/// Moves the points of the dimension or the multi-leader `id`.
fn edit_points(ctx: &mut Context<'_>, id: ObjectId, parts: &[Part], to: Point2) -> Result<()> {
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot();
    let mut points = points_of(&snapshot.get(snapshot.resolve(id)?)?.values);
    let mut leaders = leaders_of(&snapshot.get(snapshot.resolve(id)?)?.values);
    let (mut defined, mut led) = (false, false);
    for part in parts {
        match part {
            Part::Definition(i) => {
                if let Some(p) = points.get_mut(*i) {
                    p.position = to;
                    defined = true;
                }
            }
            Part::Leader(line, i) => {
                if let Some(p) = leaders.get_mut(*line).and_then(|l| l.get_mut(*i)) {
                    *p = to;
                    led = true;
                }
            }
            Part::Field(name) => {
                txn.modify(id, FieldPath::new(*name), Some(Value::Point2(to)))?;
            }
            _ => {}
        }
    }
    if defined {
        let points = points.iter().map(DefinitionPoint::to_value).collect();
        txn.modify(id, FieldPath::new("points"), Some(Value::List(points)))?;
    }
    if led {
        txn.modify(id, FieldPath::new("leaders"), Some(leaders_value(&leaders)))?;
    }
    Ok(())
}

fn run(ctx: &mut Context<'_>, p: GripParams) -> Result<Changed> {
    if !p.grip.iter().chain(&p.to).all(|v| v.is_finite()) {
        return Err(Error::new(codes::VALUE_INVALID).with_detail("field", "to"));
    }
    let (at, to) = (
        Point2::new(p.grip[0], p.grip[1]),
        Point2::new(p.to[0], p.to[1]),
    );
    let snapshot = ctx.snapshot().clone();
    let ids: Vec<ObjectId> = p.objects.iter().map(|IdParam(id)| *id).collect();
    let mut whole = Vec::new();
    let mut changed = Vec::new();
    for id in &ids {
        let parts = held(&snapshot, *id, at)?;
        if parts.is_empty() {
            continue;
        }
        refuse_locked(&snapshot, &[*id])?;
        changed.push(*id);
        if parts == [Part::Whole] {
            whole.push(*id);
            continue;
        }
        match curve_of(&snapshot, *id)? {
            Some(mut curve) => {
                for part in parts {
                    if let Some(new) = edited(&curve, part, to)? {
                        curve = new;
                    }
                }
                replace_geometry(ctx, *id, &curve)?;
            }
            None => edit_points(ctx, *id, &parts, to)?,
        }
    }
    if changed.is_empty() {
        return Err(Error::new(codes::VALUE_INVALID).with_detail("field", "grip"));
    }
    transform_entities(ctx, &whole, translation(to.x - at.x, to.y - at.y))?;
    ctx.set_selection(ids)?;
    Ok(Changed {
        objects: changed.into_iter().map(IdParam).collect(),
    })
}

/// The prompt machine: the entities, one of their grips, and where it moves.
fn next(state: &PromptState<'_>) -> Result<Step> {
    let ask = |key: &str, message: &Message, accept| {
        Ok(Step::Ask(Prompt::new(key, message.message_id, accept)))
    };
    let Some(objects) = super::selection_answer(state, "objects") else {
        return ask("objects", &OBJECTS, super::entity_selection());
    };
    let Some(grip) = super::point_answer(state, "grip") else {
        return ask("grip", &AT, super::point());
    };
    let Some(to) = super::point_answer(state, "to") else {
        return ask("to", &TO, super::point());
    };
    crate::draw::create::done(serde_json::json!({"objects": objects, "grip": grip, "to": to}))
}

/// The commands of the family.
pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        super::spec(GRIP, LABEL, DESCRIPTION, run).with_prompt(crate::draw::create::machine(
            next,
            crate::draw::create::accept_all,
        )),
    ]
}
