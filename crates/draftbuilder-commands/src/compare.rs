//! COMPARE (`draftbuilder.drawing.compare`): what differs between the open drawing and a drawing file, such
//! as an earlier copy of it. Neither is changed (DB-COLLAB-001, DB-COLLAB-002).
//!
//! Spaces are compared pairwise: the model spaces, and the layouts with the same name. Objects are matched
//! by their handle when both drawings carry the same fingerprint, and the rest by their shape. An object
//! that has a match and differs is modified; the others are added (only in the open drawing) or removed
//! (only in the file). Shapes are those of the display list, so a block reference counts as modified when
//! its block draws something else.
//!
//! Not compared: the draw order, what a dimension or hatch follows, the folder of an image, layout viewports and the definitions of layers and styles themselves.
//! Coordinates are compared as numbers of drawing units, also when the units of the drawings differ.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{
    CommandSpec, Context, IdParam, Permission, Prompt, PromptInput, PromptState, Registry, Step,
    UndoBehavior,
};
use arc_doc::{ColorSource, ColorValue, FieldDecl, Snapshot, Value, ValueType};
use arc_draft::display::{DisplayOptions, entity_list_with_links};
use arc_draft::hatch::HATCH;
use arc_draft::types::{By, entity};
use arc_draft_dxf::fields::name_of;
use arc_geom::Curve2;
use draftbuilder_model::database::Database;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{accept_all, done, machine};
use crate::error::{Message, codes};
use crate::fold::fold;
use crate::modify::grip::drawn;
use crate::open::{detect, open_output, read_drawing};
use crate::scratch::scratch;
use crate::select::candidates::{Part, default_layer, entities_of, parts_of};
use crate::select::query::hex_of;
use crate::text::text;
use crate::tolerance::drafting;

/// The identifier of the command COMPARE runs.
pub const COMPARE: &str = "draftbuilder.drawing.compare";

/// The most differences a result lists; the counts are always complete.
const MAX_LISTED: usize = 2000;
/// The most paths a result holds for one object.
const MAX_PATHS: usize = 64;
/// The points at which two curves other than polylines are compared.
const SAMPLES: u32 = 32;

/// The most pieces of an object that are matched in any order; a larger one is compared in the order given.
const MAX_PIECES: usize = 512;

/// The fields that place an object: its shape shows them, and a file may state them in another way.
const PLACING: [&str; 3] = ["points", "line_position", "boundary_objects"];
/// The fields of a pattern, which a file may hold with its lines at their final size.
const PATTERN: [&str; 3] = ["pattern", "inline", "scale"];

/// The appearance fields that count only when the entity holds the value itself: the source, the value.
const BY_PAIRS: [(usize, usize); 4] = [
    (entity::COLOR_BY, entity::COLOR),
    (entity::LINETYPE_BY, entity::LINETYPE),
    (entity::LINEWEIGHT_BY, entity::LINEWEIGHT),
    (entity::TRANSPARENCY_BY, entity::TRANSPARENCY),
];

/// Parameters of `draftbuilder.drawing.compare`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareParams {
    /// The DWG or DXF file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The distance, in drawing units, within which points are the same; the default is the drawing's linear
    /// tolerance.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// Whether the result holds the paths that draw each difference.
    #[serde(default)]
    pub outlines: bool,
}

/// How an object differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Only the open drawing has it.
    Added,
    /// Only the file has it.
    Removed,
    /// Both have it with different properties.
    Modified,
}

/// A property that differs. A value without a short form is null.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Change {
    /// The property; `geometry` for the shape.
    pub property: String,
    /// The value in the file.
    pub old: serde_json::Value,
    /// The value in the open drawing.
    pub new: serde_json::Value,
}

/// One difference.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Difference {
    /// How the object differs.
    pub class: Class,
    /// The object of the open drawing; null for a removed one.
    pub id: Option<IdParam>,
    /// The type of the object, such as `line`.
    pub kind: String,
    /// The name of its layer.
    pub layer: String,
    /// The name of its layout; null in the model space.
    pub layout: Option<String>,
    /// The properties that differ, for a modified object.
    pub changes: Vec<Change>,
    /// The paths of the object in the open drawing, in drawing units; empty when not asked for.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// The paths of the object in the file, when asked for and it is other than `outline`; else empty.
    pub old_outline: Vec<Vec<[f64; 2]>>,
}

/// The result of `draftbuilder.drawing.compare`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    /// The file.
    pub path: String,
    /// The number of objects only the open drawing has.
    pub added: usize,
    /// The number of objects only the file has.
    pub removed: usize,
    /// The number of objects that differ.
    pub modified: usize,
    /// The number of objects that are the same.
    pub same: usize,
    /// The number of objects whose shape could not be built; only their properties were compared.
    pub unreadable: usize,
    /// The differences, at most 2000 of them.
    pub differences: Vec<Difference>,
    /// The loss report of the reading.
    pub report: serde_json::Value,
}

const LABEL: Message = Message {
    message_id: "db-cmd-compare-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-compare-description",
};
const PATH: Message = Message {
    message_id: "db-cmd-compare-path",
};

/// One of the two drawings.
struct Side<'a> {
    snapshot: &'a Snapshot,
    layer: Option<ObjectId>,
}

/// What is compared of an object.
struct Item<'a> {
    id: ObjectId,
    /// The registered key of the type.
    key: &'a str,
    fields: &'a [FieldDecl],
    values: &'a [Option<Value>],
    parts: Vec<Part>,
}

impl<'a> Side<'a> {
    fn new(snapshot: &'a Snapshot) -> Self {
        Self {
            snapshot,
            layer: default_layer(snapshot),
        }
    }

    /// The spaces by the name of their layout, `None` for the model space.
    fn spaces(&self) -> BTreeMap<Option<String>, (Option<String>, ObjectId)> {
        let model = crate::model_space(self.snapshot).map(|id| (None, (None, id)));
        let layouts = crate::layout::layouts(self.snapshot).filter_map(|id| {
            let name = name_of(self.snapshot, Some(id))?;
            Some((Some(fold(&name)), (Some(name), id)))
        });
        model.into_iter().chain(layouts).collect()
    }

    /// The objects of a space in the order of their identifiers, and how many have no readable shape.
    fn items(
        &self,
        ctx: &Context<'_>,
        space: Option<ObjectId>,
        unreadable: &mut usize,
    ) -> Result<Vec<Item<'a>>> {
        let Some(space) = space else {
            return Ok(Vec::new());
        };
        let snapshot = self.snapshot;
        let links = crate::links::of(snapshot);
        let options = DisplayOptions::default();
        let mut ids = entities_of(snapshot, space);
        ids.sort_unstable();
        let mut out = Vec::with_capacity(ids.len());
        for (index, id) in ids.into_iter().enumerate() {
            if index.is_multiple_of(256) {
                ctx.checkpoint()?;
            }
            let handle = snapshot.resolve(id)?;
            let Some(key) = snapshot.type_key(handle) else {
                continue;
            };
            let Some(decl) = snapshot.registry().get(key.as_str()) else {
                continue;
            };
            let mut parts = Vec::new();
            match entity_list_with_links(snapshot, links.as_ref(), id, &options) {
                Ok(list) => {
                    for primitive in &list.primitives {
                        parts_of(primitive, &mut parts)?;
                    }
                }
                Err(_) => *unreadable += 1,
            }
            out.push(Item {
                id,
                key: key.as_str(),
                fields: &decl.schema.fields,
                values: &snapshot.get(handle)?.values,
                parts,
            });
        }
        Ok(out)
    }

    fn name(&self, id: ObjectId) -> Option<String> {
        name_of(self.snapshot, Some(id))
    }

    fn layer_name(&self, item: &Item<'_>) -> String {
        let layer = match item.values.get(entity::LAYER) {
            Some(Some(Value::Reference(id))) => Some(*id),
            _ => self.layer,
        };
        name_of(self.snapshot, layer).unwrap_or_else(|| "0".to_owned())
    }
}

/// Whether two numbers are the same but for rounding.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn near(a: Point2, b: Point2, tolerance: f64) -> bool {
    (a - b).norm() <= tolerance
}

/// The parameters at which a curve is compared; an unbounded end stands at one from the other.
fn samples(curve: &Curve2) -> impl Iterator<Item = f64> + use<> {
    let (start, end) = match curve.parameter_range() {
        (a, b) if a.is_finite() && b.is_finite() => (a, b),
        (a, _) if a.is_finite() => (a, a + 1.0),
        (_, b) if b.is_finite() => (b - 1.0, b),
        _ => (0.0, 1.0),
    };
    (0..=SAMPLES).map(move |i| start + (end - start) * f64::from(i) / f64::from(SAMPLES))
}

fn same_part(a: &Part, b: &Part, tolerance: f64) -> bool {
    match (a, b) {
        (Part::Point(a), Part::Point(b)) => near(*a, *b, tolerance),
        (Part::Curve(Curve2::Polyline(a)), Part::Curve(Curve2::Polyline(b))) => {
            a.is_closed() == b.is_closed()
                && a.vertices().len() == b.vertices().len()
                && a.vertices()
                    .iter()
                    .zip(b.vertices())
                    .all(|(a, b)| near(a.point, b.point, tolerance) && close(a.bulge, b.bulge))
        }
        (Part::Curve(a), Part::Curve(b)) => {
            std::mem::discriminant(a) == std::mem::discriminant(b)
                && samples(a)
                    .zip(samples(b))
                    .all(|(s, t)| near(a.point_at(s), b.point_at(t), tolerance))
        }
        _ => false,
    }
}

/// The points along each straight or curved piece of a shape, a polyline cut at its vertices; `None` for
/// more than [`MAX_PIECES`].
fn pieces(item: &Item<'_>) -> Option<Vec<Vec<Point2>>> {
    let mut out = Vec::new();
    for part in &item.parts {
        match part {
            Part::Point(point) => out.push(vec![*point]),
            Part::Curve(Curve2::Polyline(polyline)) => {
                let along = [0.0, 0.25, 0.5, 0.75, 1.0];
                let cut = polyline.segments().take(MAX_PIECES + 1);
                out.extend(cut.map(|s| along.map(|f| s.point_at_fraction(f)).to_vec()));
            }
            Part::Curve(curve) => {
                let every = match curve {
                    Curve2::Segment(_) | Curve2::Arc(_) => SAMPLES as usize / 4,
                    _ => 1,
                };
                let points = samples(curve).step_by(every).map(|t| curve.point_at(t));
                out.push(points.collect());
            }
        }
        if out.len() > MAX_PIECES {
            return None;
        }
    }
    Some(out)
}

/// Whether two objects draw the same. A file may hold the pieces in another order or direction, or a
/// polyline as its segments.
fn same_shape(a: &Item<'_>, b: &Item<'_>, tolerance: f64) -> bool {
    let pairs = a.parts.iter().zip(&b.parts);
    if a.parts.len() == b.parts.len() && pairs.into_iter().all(|(a, b)| same_part(a, b, tolerance))
    {
        return true;
    }
    if a.parts.len().max(b.parts.len()) < 2 {
        return false;
    }
    let (Some(a), Some(mut b)) = (pieces(a), pieces(b)) else {
        return false;
    };
    a.len() == b.len()
        && a.iter().all(|a| {
            let same = |b: &Vec<Point2>| {
                let near = |(a, b): (&Point2, &Point2)| near(*a, *b, tolerance);
                a.len() == b.len()
                    && (a.iter().zip(b).all(near) || a.iter().zip(b.iter().rev()).all(near))
            };
            let found = b.iter().position(same);
            found.map(|index| b.swap_remove(index)).is_some()
        })
}

/// Whether two values are the same, with references compared by the name of their object. Geometry and
/// references to objects without a name are always the same here: the shape shows them.
fn same_value(own: &Side<'_>, a: &Value, other: &Side<'_>, b: &Value, tolerance: f64) -> bool {
    let nested = |a: &Value, b: &Value| same_value(own, a, other, b, tolerance);
    match (a, b) {
        (Value::Geometry(_), Value::Geometry(_)) => true,
        (Value::F64(a), Value::F64(b)) => close(*a, *b),
        (Value::Quantity(a), Value::Quantity(b)) => {
            a.dimension() == b.dimension() && close(a.value(), b.value())
        }
        (Value::Point2(a), Value::Point2(b)) => near(*a, *b, tolerance),
        (Value::Point3(a), Value::Point3(b)) => (a - b).norm() <= tolerance,
        (Value::Vector3(a), Value::Vector3(b)) => {
            a.iter().zip(b.iter()).all(|(a, b)| close(*a, *b))
        }
        (Value::Transform(a), Value::Transform(b)) => {
            let (a, b) = (a.matrix(), b.matrix());
            a.iter().zip(b.iter()).all(|(a, b)| close(*a, *b))
        }
        (Value::Color(a), Value::Color(b)) => color(a) == color(b),
        (Value::Reference(a), Value::Reference(b)) => {
            own.name(*a).as_deref().map(fold) == other.name(*b).as_deref().map(fold)
        }
        (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| nested(a, b))
        }
        (Value::Map(a), Value::Map(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((k, a), (l, b))| k == l && nested(a, b))
        }
        (Value::Record(a), Value::Record(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|pair| match pair {
                    (Some(a), Some(b)) => nested(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                })
        }
        (a, b) => a == b,
    }
}

/// The color as its index, its name or `#rrggbb`.
fn color(value: &ColorValue) -> String {
    match &value.source {
        Some(ColorSource::Indexed(index)) => index.to_string(),
        Some(ColorSource::Named(name)) => name.clone(),
        None => hex_of(value.rgba),
    }
}

/// The value of a field: its default when it is absent, and the source for an appearance that the object
/// takes from its layer or block.
fn effective<'v>(item: &'v Item<'_>, index: usize) -> Option<Cow<'v, Value>> {
    if let Some((by, _)) = BY_PAIRS.iter().find(|(_, value)| *value == index) {
        let code = match item.values.get(*by) {
            Some(Some(Value::Enum(code))) => Some(*code),
            _ => None,
        };
        match By::of(code) {
            By::Layer => return Some(Cow::Owned(Value::String("by_layer".to_owned()))),
            By::Block => return Some(Cow::Owned(Value::String("by_block".to_owned()))),
            By::Object => {}
        }
    }
    let stored = item.values.get(index).and_then(Option::as_ref);
    stored
        .or_else(|| item.fields.get(index)?.default.as_ref())
        .map(Cow::Borrowed)
}

/// The value as a result tells it; null when it has no short form.
fn shown(side: &Side<'_>, field: &FieldDecl, value: Option<&Value>) -> serde_json::Value {
    use serde_json::json;
    match value {
        Some(Value::Bool(value)) => json!(value),
        Some(Value::I64(value)) => json!(value),
        Some(Value::F64(value)) => json!(value),
        Some(Value::String(value)) => json!(value),
        Some(Value::Quantity(value)) => json!(value.value()),
        Some(Value::Point2(p)) => json!([p.x, p.y]),
        Some(Value::Point3(p)) => json!([p.x, p.y, p.z]),
        Some(Value::Vector3(v)) => json!([v.x, v.y, v.z]),
        Some(Value::Color(value)) => json!(color(value)),
        Some(Value::Reference(id)) => json!(side.name(*id)),
        Some(Value::Enum(code)) => match &field.value_type {
            ValueType::Enum(variants) => {
                json!(variants.iter().find(|v| v.code == *code).map(|v| &v.name))
            }
            _ => json!(code),
        },
        _ => serde_json::Value::Null,
    }
}

/// Whether a field of two objects is the same: without a style is `Standard`, no text is an empty one, and
/// an image is known by the name of its file.
fn same_field(
    (file, old): (&Side<'_>, Option<&Value>),
    (own, new): (&Side<'_>, Option<&Value>),
    field: &FieldDecl,
    tolerance: f64,
) -> bool {
    let empty = |side: &Side<'_>, value: Option<&Value>| match value {
        None => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(Value::Reference(id)) => side.name(*id).is_none_or(|n| fold(&n) == fold("Standard")),
        Some(_) => false,
    };
    match (old, new) {
        (Some(Value::String(a)), Some(Value::String(b))) if field.name == "path" => {
            let name = |path: &str| path.rsplit(['/', '\\']).next().map(fold);
            name(a) == name(b)
        }
        (Some(Value::List(a)), Some(Value::List(b))) if field.name == "cells" => {
            let (a, b) = (in_order(a), in_order(b));
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| same_value(file, a, own, b, tolerance))
        }
        (Some(a), Some(b)) => same_value(file, a, own, b, tolerance),
        (a, b) => empty(file, a) && empty(own, b),
    }
}

/// The cells of a table by row and column, which are their first two values.
fn in_order(cells: &[Value]) -> Vec<&Value> {
    let place = |cell: &&Value| match cell {
        Value::Record(fields) => [fields.first(), fields.get(1)].map(|field| match field {
            Some(Some(Value::I64(number))) => *number,
            _ => 0,
        }),
        _ => [0; 2],
    };
    let mut out: Vec<&Value> = cells.iter().collect();
    out.sort_by_key(place);
    out
}

/// What differs from `old`, an object of the file, to `new`, one of the open drawing.
fn changes(
    file: &Side<'_>,
    old: &Item<'_>,
    own: &Side<'_>,
    new: &Item<'_>,
    tolerance: f64,
) -> Vec<Change> {
    let mut out = Vec::new();
    let moved = !same_shape(old, new, tolerance);
    if moved {
        out.push(Change {
            property: "geometry".to_owned(),
            old: serde_json::Value::Null,
            new: serde_json::Value::Null,
        });
    }
    for (index, field) in new.fields.iter().enumerate() {
        let name = field.name.as_str();
        if index == entity::DRAW_ORDER
            || BY_PAIRS.iter().any(|(by, _)| *by == index)
            || PLACING.contains(&name)
            || (!moved && old.key == HATCH && PATTERN.contains(&name))
        {
            continue;
        }
        let (a, b) = (effective(old, index), effective(new, index));
        // An object that names no layer is on layer 0.
        let same = if index == entity::LAYER {
            fold(&file.layer_name(old)) == fold(&own.layer_name(new))
        } else {
            same_field((file, a.as_deref()), (own, b.as_deref()), field, tolerance)
        };
        if !same {
            out.push(Change {
                property: field.name.clone(),
                old: shown(file, field, a.as_deref()),
                new: shown(own, field, b.as_deref()),
            });
        }
    }
    out
}

/// The type and the square of the plane, a few tolerances wide, with the first point of an object.
type Cell<'a> = (&'a str, u64, u64);

/// The number of a square, as bits so that it can be a key; adding zero makes both zeros one.
fn square(value: f64, step: f64, offset: f64) -> u64 {
    ((value / step).floor() + offset + 0.0).to_bits()
}

fn first_point(item: &Item<'_>) -> Point2 {
    match item.parts.first() {
        Some(Part::Point(point)) => *point,
        Some(Part::Curve(curve)) => samples(curve)
            .next()
            .map_or(Point2::origin(), |t| curve.point_at(t)),
        None => Point2::origin(),
    }
}

/// For each object of the open drawing the position of its match in `old`, and which of `old` are taken.
fn matched(
    ctx: &Context<'_>,
    (file, old): (&Side<'_>, &[Item<'_>]),
    (own, new): (&Side<'_>, &[Item<'_>]),
    tolerance: f64,
) -> Result<(Vec<Option<usize>>, Vec<bool>)> {
    let mut taken = vec![false; old.len()];
    let mut out = vec![None; new.len()];
    let (theirs, ours) = (Database::of(file.snapshot), Database::of(own.snapshot));
    if ours.fingerprint().is_some() && ours.fingerprint() == theirs.fingerprint() {
        let at: HashMap<ObjectId, usize> = old.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        for (slot, item) in out.iter_mut().zip(new) {
            let twin = ours.handle_of(item.id).and_then(|h| theirs.object_of(h));
            let found = twin.and_then(|id| at.get(&id).copied());
            if let Some(index) = found.filter(|i| old[*i].key == item.key && !taken[*i]) {
                taken[index] = true;
                *slot = Some(index);
            }
        }
    }
    let step = tolerance.max(1e-9) * 4.0;
    let mut cells: HashMap<Cell<'_>, Vec<usize>> = HashMap::new();
    for (index, item) in old.iter().enumerate().filter(|(i, _)| !taken[*i]) {
        let at = first_point(item);
        let cell = (item.key, square(at.x, step, 0.0), square(at.y, step, 0.0));
        cells.entry(cell).or_default().push(index);
    }
    for (index, (slot, item)) in out.iter_mut().zip(new).enumerate() {
        if index.is_multiple_of(256) {
            ctx.checkpoint()?;
        }
        if slot.is_some() {
            continue;
        }
        let at = first_point(item);
        let mut best: Option<(usize, usize)> = None;
        let around = [-1.0, 0.0, 1.0];
        for (dx, dy) in around.iter().flat_map(|x| around.map(|y| (*x, y))) {
            let cell = (item.key, square(at.x, step, dx), square(at.y, step, dy));
            for i in cells.get(&cell).into_iter().flatten() {
                if best.is_some_and(|(count, _)| count == 0) {
                    break;
                }
                if taken[*i] || !same_shape(&old[*i], item, tolerance) {
                    continue;
                }
                // Of several objects in one place the one with the fewest differences is the match.
                let count = changes(file, &old[*i], own, item, tolerance).len();
                if best.is_none_or(|(least, _)| count < least) {
                    best = Some((count, *i));
                }
            }
        }
        if let Some((_, i)) = best {
            taken[i] = true;
            *slot = Some(i);
        }
    }
    Ok((out, taken))
}

/// The paths that draw an object. An unbounded line shows as a piece of it.
fn outline(item: &Item<'_>) -> Vec<Vec<[f64; 2]>> {
    let paths = item.parts.iter().take(MAX_PATHS).map(|part| match part {
        Part::Point(p) => vec![[p.x, p.y]],
        Part::Curve(curve) => {
            let path = drawn(curve);
            if path.is_empty() {
                samples(curve)
                    .map(|t| curve.point_at(t))
                    .map(|p| [p.x, p.y])
                    .collect()
            } else {
                path
            }
        }
    });
    paths.collect()
}

/// What two drawings are compared with, and what was found so far.
struct Work {
    tolerance: f64,
    outlines: bool,
    result: CompareResult,
}

impl Work {
    fn list(
        &mut self,
        class: Class,
        (side, item): (&Side<'_>, &Item<'_>),
        layout: Option<&String>,
        changes: Vec<Change>,
        old: Option<&Item<'_>>,
    ) {
        match class {
            Class::Added => self.result.added += 1,
            Class::Removed => self.result.removed += 1,
            Class::Modified => self.result.modified += 1,
        }
        if self.result.differences.len() >= MAX_LISTED {
            return;
        }
        let paths = |item: Option<&Item<'_>>| {
            let item = item.filter(|_| self.outlines);
            item.map(outline).unwrap_or_default()
        };
        let difference = Difference {
            class,
            id: (class != Class::Removed).then_some(IdParam(item.id)),
            kind: item.key.rsplit('.').next().unwrap_or_default().to_owned(),
            layer: side.layer_name(item),
            layout: layout.cloned(),
            changes,
            outline: paths(Some(item).filter(|_| class != Class::Removed)),
            old_outline: paths(old),
        };
        self.result.differences.push(difference);
    }

    fn space(
        &mut self,
        ctx: &Context<'_>,
        layout: Option<&String>,
        (file, old): (&Side<'_>, Option<ObjectId>),
        (own, new): (&Side<'_>, Option<ObjectId>),
    ) -> Result<()> {
        let old = file.items(ctx, old, &mut self.result.unreadable)?;
        let new = own.items(ctx, new, &mut self.result.unreadable)?;
        let (matches, taken) = matched(ctx, (file, &old), (own, &new), self.tolerance)?;
        for (item, twin) in new.iter().zip(matches) {
            let Some(twin) = twin.map(|i| &old[i]) else {
                self.list(Class::Added, (own, item), layout, Vec::new(), None);
                continue;
            };
            let changes = changes(file, twin, own, item, self.tolerance);
            if changes.is_empty() {
                self.result.same += 1;
                continue;
            }
            let moved = changes.iter().any(|c| c.property == "geometry");
            let twin = moved.then_some(twin);
            self.list(Class::Modified, (own, item), layout, changes, twin);
        }
        for (item, _) in old.iter().zip(taken).filter(|(_, taken)| !taken) {
            self.list(Class::Removed, (file, item), layout, Vec::new(), Some(item));
        }
        Ok(())
    }
}

fn compare(ctx: &mut Context<'_>, p: CompareParams) -> Result<CompareResult> {
    let tolerance = p.tolerance.unwrap_or(drafting().linear);
    if !(tolerance.is_finite() && tolerance >= 0.0) {
        return Err(Error::new(codes::VALUE_INVALID).with_detail("field", "tolerance"));
    }
    let path = Path::new(&p.path);
    let format = detect(ctx, path)?;
    let output = read_drawing(ctx, path, format)?;
    let (source, opened) = scratch(ctx.session(), move |ctx| {
        open_output(ctx, output, format, None)
    })?;
    let links = crate::links::homed(&source);
    crate::links::home(&links, Some(path), ctx.session(), false);
    let current = ctx.snapshot().clone();
    let (file, own) = (Side::new(&source), Side::new(&current));
    let mut work = Work {
        tolerance,
        outlines: p.outlines,
        result: CompareResult {
            path: p.path,
            added: 0,
            removed: 0,
            modified: 0,
            same: 0,
            unreadable: 0,
            differences: Vec::new(),
            report: opened.report,
        },
    };
    let mut theirs = file.spaces();
    for (key, (name, space)) in own.spaces() {
        let twin = theirs.remove(&key).map(|(_, id)| id);
        work.space(ctx, name.as_ref(), (&file, twin), (&own, Some(space)))?;
    }
    for (name, space) in theirs.into_values() {
        work.space(ctx, name.as_ref(), (&file, Some(space)), (&own, None))?;
    }
    Ok(work.result)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    match state.answer("path") {
        // The window draws what a person compares.
        Some(PromptInput::Text(path)) => done(serde_json::json!({"path": path, "outlines": true})),
        _ => Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1)))),
    }
}

/// A path the window draws over the drawing, in drawing units.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The class of its object. The shape a modified object has in the file counts as removed.
    pub class: Class,
    /// The points; a single one for a point.
    pub path: Vec<[f64; 2]>,
}

/// The paths of the result `value` of COMPARE that belong to the layout `layout`, or to the model space.
pub(crate) fn paths(value: &serde_json::Value, layout: Option<&str>) -> Vec<Shown> {
    fn read<T: serde::de::DeserializeOwned + Default>(value: &serde_json::Value, key: &str) -> T {
        let found = value.get(key).map(T::deserialize);
        found.and_then(std::result::Result::ok).unwrap_or_default()
    }
    let mut out = Vec::new();
    let differences = value.get("differences").and_then(|d| d.as_array());
    for difference in differences.into_iter().flatten() {
        if read::<Option<String>>(difference, "layout").as_deref() != layout {
            continue;
        }
        let Some(class) = read::<Option<Class>>(difference, "class") else {
            continue;
        };
        for (key, class) in [("old_outline", Class::Removed), ("outline", class)] {
            let paths: Vec<Vec<[f64; 2]>> = read(difference, key);
            out.extend(paths.into_iter().map(|path| Shown { class, path }));
        }
    }
    out
}

/// Registers `draftbuilder.drawing.compare` (reads the drawing and a file, changes neither).
///
/// # Errors
/// `cmd.duplicate` when the identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        CommandSpec::new(COMPARE, LABEL.message_id, DESCRIPTION.message_id, compare)
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read, Permission::FileRead])
            .with_prompt(machine(next, accept_all)),
    )
}
