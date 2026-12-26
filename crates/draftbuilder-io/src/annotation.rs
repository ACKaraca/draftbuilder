//! Annotation scales in a DXF file.
//!
//! The file holds a text at the size its first scale gives it. The scales of the texts and dimensions, the
//! current annotation scale and the annotation scales of the viewports are one record of the root dictionary
//! ([`ENTRY`]), which names the objects by their handles. The record is described in
//! `docs/architecture/interoperability.md`; a change to it needs another [`RECORD_VERSION`].
//!
//! Positions are stored as offsets from a point of the object in the file, so they follow an object that
//! another application moved: the position of a text, and the first point a dimension measures from, because
//! the file moves the point of a dimension line along the line.

use std::collections::BTreeSet;

use arc_base::ObjectId;
use arc_base::math::{Point2, Vector2};
use arc_doc::{Snapshot, Value};
use arc_draft::annotation::{Representation, representations};
use arc_draft::dimension::{self, DIMENSION};
use arc_draft::layout::{VIEWPORT, viewport};
use arc_draft::leader::{MULTILEADER, multi};
use arc_draft::text::{self, RICH_TEXT, TEXT};
use arc_draft::types::f64_at;
use arc_io_dxf::{Drawing, Group, Value as Data};
use draftbuilder_model::Handle;

use crate::record::{self, find, int};

/// The name of the record in the root dictionary.
pub const ENTRY: &str = "ARC_ANNOTATION_SCALES";
/// The version of the record this module writes and reads.
pub const RECORD_VERSION: i64 = 1;
/// The most scales of one object.
const MAX_SCALES: usize = 256;

/// The group codes of the record. [`OBJECT`](code::OBJECT) starts each object and
/// [`SCALE`](code::SCALE) each of its scales.
mod code {
    pub const VERSION: i16 = 90;
    pub const CURRENT: i16 = 40;
    pub const OBJECT: i16 = 330;
    pub const ANNOTATIVE: i16 = 290;
    pub const BASE: i16 = 10;
    pub const SCALE: i16 = 41;
    pub const POSITION: i16 = 11;
    pub const TEXT_POSITION: i16 = 12;
    pub const VIEWPORT_SCALE: i16 = 42;
}

/// The field indices of an annotative type.
#[derive(Debug, Clone, Copy)]
pub struct Fields {
    /// `annotative`.
    pub annotative: usize,
    /// `scales`.
    pub scales: usize,
}

/// The annotation fields of the type `key`; `None` for a type the product does not scale.
#[must_use]
pub fn fields(key: &str) -> Option<Fields> {
    let (annotative, scales) = match key {
        TEXT => (text::field::TEXT_ANNOTATIVE, text::field::TEXT_SCALES),
        RICH_TEXT => (text::field::RICH_ANNOTATIVE, text::field::RICH_SCALES),
        DIMENSION => (dimension::field::ANNOTATIVE, dimension::field::SCALES),
        MULTILEADER => (multi::ANNOTATIVE, multi::SCALES),
        _ => return None,
    };
    Some(Fields { annotative, scales })
}

/// The point at `index`, the origin when there is none.
fn point_at(values: &[Option<Value>], index: usize) -> Point2 {
    match values.get(index) {
        Some(Some(Value::Point2(p))) => *p,
        _ => Point2::origin(),
    }
}

/// The point that the offsets of an imported object of `key` start from.
#[must_use]
pub fn anchor(key: &str, values: &[Option<Value>]) -> Point2 {
    if key == DIMENSION {
        let points = dimension::points_of(values);
        points.first().map_or_else(Point2::origin, |p| p.position)
    } else if key == MULTILEADER {
        point_at(values, multi::POSITION)
    } else {
        point_at(values, text::field::POSITION)
    }
}

/// `value` without the rounding error of a product or a quotient: 12 significant digits.
#[must_use]
pub fn rounded(value: f64) -> f64 {
    format!("{value:.11e}").parse().unwrap_or(value)
}

/// The scale 1:N that a computed `scale` stands for. Scales are compared exactly, and a viewport of a file
/// has only its two heights.
#[must_use]
pub fn exact(scale: f64) -> f64 {
    let n = rounded(scale.recip());
    if n.is_finite() && n > 0.0 {
        n.recip()
    } else {
        scale
    }
}

fn point(out: &mut Vec<Group>, code: i16, offset: Vector2) {
    out.push(Group::double(code, offset.x));
    out.push(Group::double(code + 10, offset.y));
}

/// The groups of one exported object; `None` for one that has no scales to keep.
fn groups(
    snapshot: &Snapshot,
    key: &str,
    handle: Handle,
    values: &[Option<Value>],
) -> Option<Vec<Group>> {
    let mut out = vec![Group::text(code::OBJECT, handle.to_hex())];
    if key == VIEWPORT {
        let own = f64_at(values, viewport::ANNOTATION_SCALE)?;
        let shown = exact(f64_at(values, viewport::SCALE)?);
        #[expect(clippy::float_cmp, reason = "stored scales are compared exactly")]
        if own == shown {
            return None;
        }
        out.push(Group::double(code::VIEWPORT_SCALE, own));
        return Some(out);
    }
    let fields = fields(key)?;
    let annotative = matches!(values.get(fields.annotative), Some(Some(Value::Bool(true))));
    let scales = representations(values.get(fields.scales).and_then(Option::as_ref));
    if !annotative && scales.is_empty() {
        return None;
    }
    out.push(Group {
        code: code::ANNOTATIVE,
        value: Data::Bool(annotative),
    });
    let base = anchor(key, values);
    let written = if key == DIMENSION {
        // The export writes the point where the geometry it belongs to has it now.
        let points = dimension::points_of(values);
        let point = points.first()?;
        let now = dimension::resolve_definition_point(snapshot, point);
        now.ok().flatten().unwrap_or(point.position)
    } else {
        // The export writes an annotative text where its first scale has it.
        let first = scales.first().filter(|_| annotative);
        let written = first.and_then(|r| r.position).unwrap_or(base);
        if written != base {
            point(&mut out, code::BASE, base - written);
        }
        written
    };
    for r in scales {
        out.push(Group::double(code::SCALE, r.scale));
        if let Some(p) = r.position {
            point(&mut out, code::POSITION, p - written);
        }
        if let Some(p) = r.text_position {
            point(&mut out, code::TEXT_POSITION, p - written);
        }
    }
    Some(out)
}

/// Adds the record to the exported `drawing`, whose objects have `handles`, when it has something to keep.
/// `current` is the N of the current annotation scale 1:N, when the drawing stores one.
pub(crate) fn write(
    snapshot: &Snapshot,
    drawing: &mut Drawing,
    floor: u64,
    current: Option<f64>,
    handles: &[(ObjectId, Handle)],
) {
    let mut out = vec![Group::int(code::VERSION, RECORD_VERSION)];
    out.extend(current.map(|n| Group::double(code::CURRENT, n)));
    for (id, handle) in handles {
        let Ok(at) = snapshot.resolve(*id) else {
            continue;
        };
        if let (Some(key), Ok(object)) = (snapshot.type_key(at), snapshot.get(at)) {
            out.extend(
                groups(snapshot, key.as_str(), *handle, &object.values)
                    .into_iter()
                    .flatten(),
            );
        }
    }
    if out.len() > 1 {
        record::add(drawing, floor, vec![(ENTRY.to_owned(), None, out)]);
    }
}

/// What the record says of one object.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The handle of the object in the file.
    pub handle: Handle,
    /// The scales.
    pub kind: EntryKind,
}

/// The scales of an [`Entry`].
#[derive(Debug, Clone, PartialEq)]
pub enum EntryKind {
    /// The annotation scale of a viewport.
    Viewport(f64),
    /// The scales of a text or a dimension.
    Object {
        /// Whether the object is annotative.
        annotative: bool,
        /// The position of a text, from the one in the file; zero for a dimension.
        base: Vector2,
        /// The scales, with positions from the [`anchor`] in the file as points.
        scales: Vec<Representation>,
    },
}

/// The record of a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scales {
    /// The N of the current annotation scale 1:N.
    pub current: Option<f64>,
    /// The objects with scales.
    pub entries: Vec<Entry>,
    /// The number of damaged objects, and of records of another version.
    pub unread: u64,
}

/// A finite number above zero.
fn positive(value: Option<&Data>) -> Option<f64> {
    match value {
        Some(Data::Double(v)) if v.is_finite() && *v > 0.0 => Some(*v),
        _ => None,
    }
}

/// A point that may be absent; `None` when it is damaged.
#[expect(clippy::option_option, reason = "invalid and absent are two answers")]
fn offset(groups: &[Group], code: i16) -> Option<Option<Vector2>> {
    match (find(groups, code), find(groups, code + 10)) {
        (None, None) => Some(None),
        (Some(Data::Double(x)), Some(Data::Double(y))) if x.is_finite() && y.is_finite() => {
            Some(Some(Vector2::new(*x, *y)))
        }
        _ => None,
    }
}

/// The object that starts with [`code::OBJECT`]; `None` when it is damaged.
fn entry(groups: &[Group]) -> Option<Entry> {
    let handle = Handle::new(groups.first()?.as_handle()?.0)?;
    if let Some(scale) = find(groups, code::VIEWPORT_SCALE) {
        let kind = EntryKind::Viewport(positive(Some(scale))?);
        return Some(Entry { handle, kind });
    }
    let start = groups.iter().position(|g| g.code == code::SCALE);
    let (head, scales) = groups.split_at(start.unwrap_or(groups.len()));
    let Some(Data::Bool(annotative)) = find(head, code::ANNOTATIVE) else {
        return None;
    };
    let mut found: Vec<Representation> = Vec::new();
    for groups in scales.chunk_by(|_, next| next.code != code::SCALE) {
        let scale = positive(find(groups, code::SCALE))?;
        #[expect(clippy::float_cmp, reason = "stored scales are compared exactly")]
        if found.len() == MAX_SCALES || found.iter().any(|r| r.scale == scale) {
            return None;
        }
        found.push(Representation {
            scale,
            position: offset(groups, code::POSITION)?.map(Point2::from),
            text_position: offset(groups, code::TEXT_POSITION)?.map(Point2::from),
        });
    }
    let kind = EntryKind::Object {
        annotative: *annotative,
        base: offset(head, code::BASE)?.unwrap_or_default(),
        scales: found,
    };
    Some(Entry { handle, kind })
}

/// Takes the record out of `drawing`, with its entry in the root dictionary. Reading is total: a damaged
/// object is counted and left out.
pub fn take(drawing: &mut Drawing) -> Scales {
    let mut out = Scales::default();
    let mut seen = BTreeSet::new();
    for (_, groups) in record::take(drawing, |name| name == ENTRY) {
        let start = groups.iter().position(|g| g.code == code::OBJECT);
        let (head, objects) = groups.split_at(start.unwrap_or(groups.len()));
        if int(head, code::VERSION) != Some(RECORD_VERSION) {
            out.unread += 1;
            continue;
        }
        out.current = positive(find(head, code::CURRENT));
        for groups in objects.chunk_by(|_, next| next.code != code::OBJECT) {
            match entry(groups).filter(|e| seen.insert(e.handle)) {
                Some(entry) => out.entries.push(entry),
                None => out.unread += 1,
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_object_is_counted_and_left_out() {
        let good = || {
            vec![
                Group::text(code::OBJECT, "1F"),
                Group {
                    code: code::ANNOTATIVE,
                    value: Data::Bool(true),
                },
                Group::double(code::SCALE, 0.01),
                Group::double(code::POSITION, 1.0),
                Group::double(code::POSITION + 10, 2.0),
            ]
        };
        assert!(entry(&good()).is_some());
        let viewport = |scale| {
            entry(&[
                Group::text(code::OBJECT, "1F"),
                Group::double(code::VIEWPORT_SCALE, scale),
            ])
        };
        assert!(viewport(0.5).is_some() && viewport(-1.0).is_none());
        for (at, change) in [
            (0, Group::text(code::OBJECT, "no handle")),
            (0, Group::text(code::OBJECT, "0")),
            (1, Group::int(code::ANNOTATIVE, 1)),
            (2, Group::double(code::SCALE, 0.0)),
            (2, Group::double(code::SCALE, f64::NAN)),
            (3, Group::double(code::POSITION, f64::INFINITY)),
            (4, Group::double(code::BASE, 1.0)),
        ] {
            let mut groups = good();
            groups[at] = change.clone();
            assert!(entry(&groups).is_none(), "{change:?}");
        }
        let mut twice = good();
        twice.push(Group::double(code::SCALE, 0.01));
        assert!(entry(&twice).is_none());
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the scales must be equal bit by bit")]
    fn a_computed_scale_becomes_the_scale_it_stands_for() {
        for n in [1.0_f64, 3.0, 20.0, 50.0, 100.0, 0.5, 12.5] {
            for height in [140.0, 277.0, 33.3] {
                assert_eq!(exact(height / (height * n)), n.recip());
            }
        }
    }
}
