//! STRETCH (`draftbuilder.modify.stretch`, typed `STRETCH`, alias `S`). The entities that lie entirely
//! inside a window move with the displacement. The entities that the window crosses change only at the
//! points inside the window, which move with the displacement; the rest of the geometry stays:
//!
//! - a segment: each end inside the window moves; a segment with both ends inside is one of the entities
//!   that lie wholly inside, and moves as a whole;
//! - a polyline: each vertex inside the window moves; the bulges of its segments are kept;
//! - an arc: one end inside the window moves, and the arc is the circle through the moved end, the
//!   other end and the midpoint of the original arc; both ends inside move with the displacement, and the
//!   arc moves as a whole.
//!
//! - a dimension: its points on geometry follow the geometry; its other points, its dimension line and
//!   its text move when they are inside the window or the whole dimension is;
//! - a hatch that follows its boundary changes with it; the vertices of another hatch move when they are
//!   inside the window.
//!
//! Other kinds that the window crosses (circles, texts and the rest) are refused
//! with `db.cmd.stretch_unsupported`: which of their points move is not defined for them. The selection
//! includes locked entities, and a locked entity that the window moves or crosses is refused with
//! `draft.layer.locked`, so no joint is torn silently. An arc whose stretched form would turn the other way
//! is refused (reason `direction`) rather than stored reversed. Non-finite inputs are refused.

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam};
use arc_doc::{FieldPath, GeometryBytes, Value};
use arc_draft::dimension::{DIMENSION, DefinitionPoint, points_of, resolve_definition_point};
use arc_draft::hatch::HATCH;
use arc_draft::image::{IMAGE, Placed};
use arc_draft::types::{ARC, LINE, POLYLINE};
use arc_draft_dxf::fields::Reader;
use arc_geom::encoding::GeomCodec;
use arc_geom::{Arc2, Curve2, Polyline2, Segment2};
use schemars::JsonSchema;
use serde::Deserialize;

use super::transform::{Changed, transform_entities, translation};
use super::{entity_key, refuse_locked, replace_geometry};
use crate::draw::geometry::arc_through;
use crate::error::{Message, codes};
use crate::hatch::boundary_objects;
use crate::select::{candidates::Options, methods};

/// Parameters of `draftbuilder.modify.stretch`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StretchParams {
    /// One corner of the window, in drawing units.
    pub first: [f64; 2],
    /// The opposite corner of the window, in drawing units.
    pub second: [f64; 2],
    /// The displacement, in drawing units. Give it, or `base` and `to`.
    #[serde(default)]
    pub displacement: Option<[f64; 2]>,
    /// The base point, in drawing units.
    #[serde(default)]
    pub base: Option<[f64; 2]>,
    /// The second point, in drawing units; the displacement is `to − base`.
    #[serde(default)]
    pub to: Option<[f64; 2]>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-modify-stretch-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-modify-stretch-description",
};

/// Whether `p` lies in the window with the corners `a` and `b` (on its boundary counts).
fn inside(window: [Point2; 2], p: Point2) -> bool {
    let (lo_x, hi_x) = (window[0].x.min(window[1].x), window[0].x.max(window[1].x));
    let (lo_y, hi_y) = (window[0].y.min(window[1].y), window[0].y.max(window[1].y));
    p.x >= lo_x && p.x <= hi_x && p.y >= lo_y && p.y <= hi_y
}

/// The new geometry of a crossed entity, or `None` when none of its points is inside the window.
fn stretched(key: &str, curve: &Curve2, window: [Point2; 2], d: Point2) -> Result<Option<Curve2>> {
    let moved = |p: Point2| {
        if inside(window, p) {
            Point2::new(p.x + d.x, p.y + d.y)
        } else {
            p
        }
    };
    match (key, curve) {
        (LINE, Curve2::Segment(s)) => {
            let (start, end) = (s.start(), s.end());
            if !inside(window, start) && !inside(window, end) {
                return Ok(None);
            }
            Ok(Some(Curve2::Segment(Segment2::new(
                moved(start),
                moved(end),
            )?)))
        }
        (POLYLINE, Curve2::Polyline(p)) => {
            let mut vertices = p.vertices().to_vec();
            let mut changed = false;
            for vertex in &mut vertices {
                if inside(window, vertex.point) {
                    vertex.point = moved(vertex.point);
                    changed = true;
                }
            }
            if !changed {
                return Ok(None);
            }
            Ok(Some(Curve2::Polyline(Polyline2::new(
                vertices,
                p.is_closed(),
            )?)))
        }
        (ARC, Curve2::Arc(a)) => {
            let start = Point2::new(
                a.center().x + a.radius() * a.start_angle().cos(),
                a.center().y + a.radius() * a.start_angle().sin(),
            );
            let end_angle = a.start_angle() + a.sweep();
            let end = Point2::new(
                a.center().x + a.radius() * end_angle.cos(),
                a.center().y + a.radius() * end_angle.sin(),
            );
            let (in_start, in_end) = (inside(window, start), inside(window, end));
            if !in_start && !in_end {
                return Ok(None);
            }
            if in_start && in_end {
                // Both ends move with the displacement: the arc moves as a whole.
                let center = Point2::new(a.center().x + d.x, a.center().y + d.y);
                return Ok(Some(Curve2::Arc(Arc2::new(
                    center,
                    a.radius(),
                    a.start_angle(),
                    a.sweep(),
                )?)));
            }
            let middle_angle = a.start_angle() + 0.5 * a.sweep();
            let middle = Point2::new(
                a.center().x + a.radius() * middle_angle.cos(),
                a.center().y + a.radius() * middle_angle.sin(),
            );
            let new_start = moved(start);
            let new_end = moved(end);
            let arc = arc_through(new_start, middle, new_end)?;
            // The arc through the moved ends turns the way the original did, or it is refused: a stored arc
            // with the opposite sweep would be the reversed entity.
            if arc.sweep().signum() != a.sweep().signum() {
                return Err(Error::new(codes::STRETCH_UNSUPPORTED)
                    .with_detail("kind", key.to_owned())
                    .with_detail("reason", "direction"));
            }
            Ok(Some(Curve2::Arc(arc)))
        }
        _ => Err(Error::new(codes::STRETCH_UNSUPPORTED).with_detail("kind", key.to_owned())),
    }
}

/// Stretches the hatch `id`. One that follows its boundary only keeps the point it was made around
/// inside the area; the loops of another one change like polylines.
fn stretch_hatch(
    ctx: &mut Context<'_>,
    id: ObjectId,
    window: [Point2; 2],
    d: Point2,
) -> Result<()> {
    let snapshot = ctx.txn()?.snapshot().clone();
    let object = snapshot.get(snapshot.resolve(id)?)?;
    let reader = Reader::new(snapshot.registry(), HATCH, &object.values);
    if !boundary_objects(&snapshot, id)?.is_empty() {
        if let Some(Value::Point2(pick)) = reader.get("pick")
            && inside(window, *pick)
        {
            let to = Value::Point2(Point2::new(pick.x + d.x, pick.y + d.y));
            ctx.txn()?.modify(id, FieldPath::new("pick"), Some(to))?;
        }
        return Ok(());
    }
    let Some(Value::List(loops)) = reader.get("loops") else {
        return Ok(());
    };
    let mut new = Vec::with_capacity(loops.len());
    for item in loops {
        let Value::Geometry(bytes) = item else {
            continue;
        };
        let curve = Curve2::decode(&bytes.0, ctx.limits())?;
        let curve = stretched(POLYLINE, &curve, window, d)?.unwrap_or(curve);
        new.push(Value::Geometry(GeometryBytes(curve.encode())));
    }
    ctx.txn()?
        .modify(id, FieldPath::new("loops"), Some(Value::List(new)))
}

/// Moves the points of the dimension `id` that the window takes along; `whole` when all of it lies
/// inside. A point associated with geometry follows that geometry by itself.
fn stretch_dimension(
    ctx: &mut Context<'_>,
    id: ObjectId,
    whole: bool,
    window: [Point2; 2],
    d: Point2,
) -> Result<()> {
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot();
    let object = snapshot.get(snapshot.resolve(id)?)?;
    let moved = |p: Point2| (whole || inside(window, p)).then(|| Point2::new(p.x + d.x, p.y + d.y));
    let mut changes = Vec::new();
    let mut points = points_of(&object.values);
    let mut changed = false;
    for p in &mut points {
        if resolve_definition_point(snapshot, p)?.is_none()
            && let Some(to) = moved(p.position)
        {
            p.position = to;
            changed = true;
        }
    }
    if changed {
        let points = points.iter().map(DefinitionPoint::to_value).collect();
        changes.push(("points", Value::List(points)));
    }
    let reader = Reader::new(snapshot.registry(), DIMENSION, &object.values);
    for name in ["line_position", "text_position"] {
        if let Some(Value::Point2(p)) = reader.get(name)
            && let Some(to) = moved(*p)
        {
            changes.push((name, Value::Point2(to)));
        }
    }
    for (name, value) in changes {
        txn.modify(id, FieldPath::new(name), Some(value))?;
    }
    Ok(())
}

fn run(ctx: &mut Context<'_>, p: StretchParams) -> Result<Changed> {
    let displacement = match (p.displacement, p.base, p.to) {
        (Some(d), None, None) => d,
        (None, Some(b), Some(t)) => [t[0] - b[0], t[1] - b[1]],
        _ => return Err(Error::new(codes::PARAMS_CONFLICT).with_detail("field", "displacement")),
    };
    let finite = |p: [f64; 2]| p.iter().all(|v| v.is_finite());
    if !(finite(p.first) && finite(p.second) && finite(displacement)) {
        return Err(Error::new(codes::VALUE_INVALID).with_detail("field", "window"));
    }
    let snapshot = ctx.snapshot().clone();
    let space = crate::current_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let window = [
        Point2::new(p.first[0], p.first[1]),
        Point2::new(p.second[0], p.second[1]),
    ];
    // Locked entities are selected too: a moved or crossed locked entity is refused below, so the
    // command never tears a joint silently by leaving a locked neighbour where it was.
    let options = Options {
        include_locked: true,
    };
    let whole = methods::select_window(&snapshot, space, window, &options)?.ids;
    let crossed = methods::select_crossing(&snapshot, space, window, &options)?.ids;
    let partly: Vec<ObjectId> = crossed
        .into_iter()
        .filter(|id| !whole.contains(id))
        .collect();
    refuse_locked(&snapshot, &whole)?;
    refuse_locked(&snapshot, &partly)?;
    let mut planned: Vec<(ObjectId, Curve2)> = Vec::new();
    let mut dimensions = Vec::new();
    let mut hatches = Vec::new();
    let mut moving = Vec::new();
    for id in &whole {
        if entity_key(&snapshot, *id)? == DIMENSION {
            dimensions.push((*id, true));
        } else if entity_key(&snapshot, *id)? == HATCH
            && !boundary_objects(&snapshot, *id)?.is_empty()
        {
            hatches.push(*id);
        } else {
            moving.push(*id);
        }
    }
    for id in &partly {
        let key = entity_key(&snapshot, *id)?;
        if key == DIMENSION {
            dimensions.push((*id, false));
            continue;
        }
        if key == HATCH {
            hatches.push(*id);
            continue;
        }
        if key == IMAGE {
            // An image keeps its shape: it moves when its corner is in the window.
            let object = snapshot.get(snapshot.resolve(*id)?)?;
            if inside(window, Placed::from_values(&object.values)?.position) {
                moving.push(*id);
            }
            continue;
        }
        let curve = super::required_curve(&snapshot, *id)?;
        if let Some(new) = stretched(
            &key,
            &curve,
            window,
            Point2::new(displacement[0], displacement[1]),
        )? {
            planned.push((*id, new));
        }
    }
    // The dimensions go first: their points are read before the geometry changes.
    let d = Point2::new(displacement[0], displacement[1]);
    for (id, whole) in dimensions {
        stretch_dimension(ctx, id, whole, window, d)?;
    }
    for id in hatches {
        stretch_hatch(ctx, id, window, d)?;
    }
    transform_entities(ctx, &moving, translation(displacement[0], displacement[1]))?;
    for (id, curve) in &planned {
        replace_geometry(ctx, *id, curve)?;
    }
    let mut out = whole;
    out.extend(partly);
    ctx.set_selection(out.clone())?;
    Ok(Changed {
        objects: out.into_iter().map(IdParam).collect(),
    })
}

const FIRST: Message = Message {
    message_id: "db-cmd-modify-stretch-first",
};
const SECOND: Message = Message {
    message_id: "db-cmd-modify-stretch-second",
};
const BASE: Message = Message {
    message_id: "db-cmd-modify-stretch-base",
};
const TO: Message = Message {
    message_id: "db-cmd-modify-stretch-to",
};

/// The prompt machine: the crossing window, then the base point and the second point.
fn next(state: &arc_command::PromptState<'_>) -> arc_base::Result<arc_command::Step> {
    use arc_command::{Prompt, Step};
    let Some(first) = super::point_answer(state, "first") else {
        return Ok(Step::Ask(Prompt::new(
            "first",
            FIRST.message_id,
            super::point(),
        )));
    };
    let Some(second) = super::point_answer(state, "second") else {
        return Ok(Step::Ask(Prompt::new(
            "second",
            SECOND.message_id,
            super::point(),
        )));
    };
    let Some(base) = super::point_answer(state, "base") else {
        return Ok(Step::Ask(Prompt::new(
            "base",
            BASE.message_id,
            super::point(),
        )));
    };
    let Some(to) = super::point_answer(state, "to") else {
        return Ok(Step::Ask(Prompt::new("to", TO.message_id, super::point())));
    };
    crate::draw::create::done(serde_json::json!({
        "first": first, "second": second, "base": base, "to": to
    }))
}

/// The commands of the family.
pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        super::spec("draftbuilder.modify.stretch", LABEL, DESCRIPTION, run).with_prompt(
            crate::draw::create::machine(next, crate::draw::create::accept_all),
        ),
    ]
}
