//! Plot style tables in a DXF file.
//!
//! The format has no place for a plot style table, so each one is an extension record (`XRECORD`) of the
//! root dictionary under a name that starts with [`ENTRY_PREFIX`]. Other applications keep or ignore it.
//! The record is described in `docs/architecture/interoperability.md`; a change to it needs another
//! [`RECORD_VERSION`].
//!
//! Reading is total: a record that is damaged, out of range or of another version is `None`.

use std::collections::BTreeSet;

use arc_base::{Color, ObjectId};
use arc_doc::{ColorSource, ColorValue, Snapshot, Value};
use arc_draft::plot_style::{MAX_STYLES, PLOT_STYLE_TABLE, style, table};
use arc_draft::types::{MAX_LINEWEIGHT_MM, NAME_BYTES, TEXT_BYTES};
use arc_draft_dxf::fields::name_of;
use arc_io_dxf::model::{Dictionary, DictionaryEntry, Table, XRecord};
use arc_io_dxf::{Drawing, Entity, EntityKind, Group, Object, ObjectKind, Value as Data};
use draftbuilder_model::Handle;

/// The start of the name of each record in the root dictionary; a number follows.
pub const ENTRY_PREFIX: &str = "ARC_PLOT_STYLE_TABLE_";
/// The version of the record this module writes and reads.
pub const RECORD_VERSION: i64 = 1;

/// The group codes of the record. [`INDEX`](code::INDEX) starts each style.
mod code {
    pub const VERSION: i16 = 90;
    pub const TABLE_NAME: i16 = 1;
    pub const KIND: i16 = 70;
    pub const DESCRIPTION: i16 = 3;
    pub const INDEX: i16 = 71;
    pub const STYLE_NAME: i16 = 2;
    pub const RGBA: i16 = 40;
    pub const COLOR_INDEX: i16 = 62;
    pub const COLOR_NAME: i16 = 4;
    pub const LINEWEIGHT: i16 = 44;
    pub const SCREENING: i16 = 45;
    pub const LINETYPE: i16 = 6;
    pub const END: i16 = 72;
    pub const JOIN: i16 = 73;
}

/// A table record taken out of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The handle of the record, if it has one.
    pub handle: Option<Handle>,
    groups: Vec<Group>,
}

/// Every handle a drawing uses.
fn handles(drawing: &Drawing) -> BTreeSet<u64> {
    fn entity(e: &Entity, out: &mut BTreeSet<u64>) {
        out.extend(e.source_id().map(|h| h.0));
        let (children, end) = match &e.kind {
            EntityKind::Polyline(p) => (&p.vertices, &p.seqend),
            EntityKind::Insert(i) => (&i.attribs, &i.seqend),
            _ => return,
        };
        for child in children.iter().chain(end.as_deref()) {
            entity(child, out);
        }
    }
    fn table<T>(t: Option<&Table<T>>, out: &mut BTreeSet<u64>) {
        if let Some(t) = t {
            out.extend(t.head.handle.map(|h| h.0));
            out.extend(t.entries.iter().filter_map(|e| e.head.handle).map(|h| h.0));
        }
    }
    let mut out = BTreeSet::new();
    let t = &drawing.tables;
    table(t.vports.as_ref(), &mut out);
    table(t.linetypes.as_ref(), &mut out);
    table(t.layers.as_ref(), &mut out);
    table(t.styles.as_ref(), &mut out);
    table(t.views.as_ref(), &mut out);
    table(t.ucs.as_ref(), &mut out);
    table(t.appids.as_ref(), &mut out);
    table(t.dimstyles.as_ref(), &mut out);
    table(t.block_records.as_ref(), &mut out);
    let preserved = t.preserved.iter().flat_map(|p| &p.entries);
    out.extend(preserved.filter_map(|r| r.handle()).map(|h| h.0));
    for block in &drawing.blocks {
        for e in [&block.begin, &block.end]
            .into_iter()
            .chain(&block.entities)
        {
            entity(e, &mut out);
        }
    }
    for e in &drawing.entities {
        entity(e, &mut out);
    }
    let objects = drawing.objects.iter().filter_map(Object::source_id);
    out.extend(objects.map(|h| h.0));
    out
}

/// The dictionary of an object without an owner, which the root dictionary is.
fn root_of(object: &mut Object) -> Option<&mut Dictionary> {
    match &mut object.kind {
        ObjectKind::Dictionary(d) if object.head.owner.is_none_or(|h| h.0 == 0) => Some(d),
        _ => None,
    }
}

/// Adds the plot style tables of `snapshot` to the exported `drawing` and returns the handle of each. A
/// table keeps the handle `bound` gives; another gets one above `floor` and every handle in use.
pub fn write(
    snapshot: &Snapshot,
    drawing: &mut Drawing,
    floor: u64,
    bound: impl Fn(ObjectId) -> Option<Handle>,
) -> Vec<(ObjectId, Handle)> {
    let Ok(tables) = snapshot.iter_type(PLOT_STYLE_TABLE) else {
        return Vec::new();
    };
    let tables: Vec<_> = tables.map(|(_, object)| object).collect();
    if tables.is_empty() {
        return Vec::new();
    }
    let mut used = handles(drawing);
    let mut top = used.last().copied().unwrap_or(0).max(floor);
    let Some(at) = drawing
        .objects
        .iter_mut()
        .position(|o| root_of(o).is_some())
    else {
        return Vec::new();
    };
    let owner = drawing.objects.get(at).and_then(|o| o.head.handle);
    let mut written = Vec::new();
    let mut entries = Vec::new();
    for (number, object) in (1..).zip(tables) {
        let kept = bound(object.id).filter(|h| used.insert(h.value()));
        let handle = kept.or_else(|| {
            top = top.saturating_add(1);
            Handle::new(top)
        });
        let Some(handle) = handle else { continue };
        let mut record = Object::new(ObjectKind::XRecord(XRecord {
            cloning: Some(1),
            data: groups(snapshot, &object.values),
        }));
        let number: u64 = number;
        record.head.handle = Some(arc_io_dxf::Handle(handle.value()));
        record.head.owner = owner;
        drawing.objects.push(record);
        entries.push(DictionaryEntry {
            name: format!("{ENTRY_PREFIX}{number}"),
            handle: arc_io_dxf::Handle(handle.value()),
            hard_owner: true,
        });
        written.push((object.id, handle));
    }
    if let Some(root) = drawing.objects.get_mut(at).and_then(root_of) {
        root.entries.extend(entries);
    }
    written
}

/// The groups of the table with the stored `values`.
fn groups(snapshot: &Snapshot, values: &[Option<Value>]) -> Vec<Group> {
    let mut out = vec![Group::int(code::VERSION, RECORD_VERSION)];
    put(&mut out, code::TABLE_NAME, values.get(table::NAME));
    put(&mut out, code::KIND, values.get(table::KIND));
    put(&mut out, code::DESCRIPTION, values.get(table::DESCRIPTION));
    let Some(Some(Value::List(styles))) = values.get(table::STYLES) else {
        return out;
    };
    for record in styles {
        let Value::Record(fields) = record else {
            continue;
        };
        let index = match fields.get(style::INDEX) {
            Some(Some(Value::I64(index))) => *index,
            _ => -1,
        };
        out.push(Group::int(code::INDEX, index));
        put(&mut out, code::STYLE_NAME, fields.get(style::NAME));
        if let Some(Some(Value::Color(color))) = fields.get(style::COLOR) {
            let c = color.rgba;
            for (code, part) in (code::RGBA..).zip([c.r, c.g, c.b, c.a]) {
                out.push(Group::double(code, f64::from(part)));
            }
            match &color.source {
                Some(ColorSource::Indexed(i)) => {
                    out.push(Group::int(code::COLOR_INDEX, i64::from(*i)));
                }
                Some(ColorSource::Named(name)) => {
                    out.push(Group::text(code::COLOR_NAME, name.clone()));
                }
                None => {}
            }
        }
        put(&mut out, code::LINEWEIGHT, fields.get(style::LINEWEIGHT));
        put(&mut out, code::SCREENING, fields.get(style::SCREENING));
        if let Some(Some(Value::Reference(id))) = fields.get(style::LINETYPE)
            && let Some(name) = name_of(snapshot, Some(*id))
        {
            out.push(Group::text(code::LINETYPE, name));
        }
        put(&mut out, code::END, fields.get(style::END));
        put(&mut out, code::JOIN, fields.get(style::JOIN));
    }
    out
}

/// Adds the group of a text, a real or an enumeration value.
fn put(out: &mut Vec<Group>, code: i16, value: Option<&Option<Value>>) {
    out.extend(match value.and_then(Option::as_ref) {
        Some(Value::String(text)) => Some(Group::text(code, text.clone())),
        Some(Value::F64(v)) => Some(Group::double(code, *v)),
        Some(Value::Enum(v)) => Some(Group::int(code, i64::from(*v))),
        _ => None,
    });
}

/// Takes the table records out of `drawing`, with their entries in the root dictionary, in the order of
/// the file. An entry of that name that leads to anything else stays.
pub fn take(drawing: &mut Drawing) -> Vec<Record> {
    let ours = |e: &DictionaryEntry| e.name.starts_with(ENTRY_PREFIX);
    let roots = drawing.objects.iter_mut().filter_map(root_of);
    let listed: BTreeSet<u64> = roots
        .flat_map(|d| d.entries.iter().filter(|e| ours(e)).map(|e| e.handle.0))
        .collect();
    if listed.is_empty() {
        return Vec::new();
    }
    let mut records = Vec::new();
    let mut taken = BTreeSet::new();
    drawing.objects.retain_mut(|object| {
        let handle = object.head.handle.map_or(0, |h| h.0);
        match &mut object.kind {
            ObjectKind::XRecord(x) if listed.contains(&handle) => {
                taken.insert(handle);
                records.push(Record {
                    handle: Handle::new(handle),
                    groups: std::mem::take(&mut x.data),
                });
                false
            }
            _ => true,
        }
    });
    for root in drawing.objects.iter_mut().filter_map(root_of) {
        root.entries
            .retain(|e| !(ours(e) && taken.contains(&e.handle.0)));
    }
    records
}

impl Record {
    /// The values of the table object the record holds; `None` when they are not a valid table.
    /// `linetype` finds a linetype by name, and a style that names one it does not find is not valid.
    #[must_use]
    pub fn values(
        &self,
        linetype: impl Fn(&str) -> Option<ObjectId>,
    ) -> Option<Vec<Option<Value>>> {
        let start = self.groups.iter().position(|g| g.code == code::INDEX);
        let (head, styles) = self.groups.split_at(start.unwrap_or(self.groups.len()));
        if int(head, code::VERSION)? != RECORD_VERSION {
            return None;
        }
        let name = text(head, code::TABLE_NAME, NAME_BYTES)?.filter(|n| !n.is_empty())?;
        let kind = variant(head, code::KIND, 1)?;
        let description = text(head, code::DESCRIPTION, TEXT_BYTES)?;
        let mut keys = BTreeSet::new();
        let mut records = Vec::new();
        for groups in styles.chunk_by(|_, next| next.code != code::INDEX) {
            let fields = style_of(groups, &linetype)?;
            // The key of a style: the name in a named table, the color index in the other kind.
            let key = match fields.get(if kind == 1 { style::NAME } else { style::INDEX }) {
                Some(Some(Value::String(name))) if !name.is_empty() => (Some(name.clone()), 0),
                Some(Some(Value::I64(index))) => (None, *index),
                _ => return None,
            };
            if !keys.insert(key) || keys.len() as u64 > MAX_STYLES {
                return None;
            }
            records.push(Value::Record(fields));
        }
        Some(vec![
            Some(Value::String(name)),
            Some(Value::Enum(kind)),
            description.map(Value::String),
            Some(Value::List(records)),
        ])
    }
}

/// The fields of one style.
fn style_of(
    groups: &[Group],
    linetype: &impl Fn(&str) -> Option<ObjectId>,
) -> Option<Vec<Option<Value>>> {
    let index = match int(groups, code::INDEX)? {
        -1 => None,
        index => Some(i64::from(u8::try_from(index).ok()?)),
    };
    let color = match real(groups, code::RGBA, f64::from(f32::MAX))? {
        None => None,
        Some(r) => {
            let part = |n: i16| real(groups, code::RGBA + n, f64::from(f32::MAX)).flatten();
            let source = match text(groups, code::COLOR_NAME, NAME_BYTES)? {
                Some(name) => Some(ColorSource::Named(name)),
                None if find(groups, code::COLOR_INDEX).is_some() => Some(ColorSource::Indexed(
                    u8::try_from(int(groups, code::COLOR_INDEX)?).ok()?,
                )),
                None => None,
            };
            #[expect(clippy::cast_possible_truncation, reason = "colors are stored as f32")]
            let rgba = Color::new(r as f32, part(1)? as f32, part(2)? as f32, part(3)? as f32);
            Some(Value::Color(Box::new(ColorValue { rgba, source })))
        }
    };
    let linetype = match text(groups, code::LINETYPE, NAME_BYTES)? {
        Some(name) => Some(Value::Reference(linetype(&name)?)),
        None => None,
    };
    Some(vec![
        text(groups, code::STYLE_NAME, NAME_BYTES)?.map(Value::String),
        index.map(Value::I64),
        color,
        real(groups, code::LINEWEIGHT, MAX_LINEWEIGHT_MM)?.map(Value::F64),
        Some(Value::F64(
            real(groups, code::SCREENING, 100.0)?.unwrap_or(100.0),
        )),
        linetype,
        Some(Value::Enum(variant(groups, code::END, 2)?)),
        Some(Value::Enum(variant(groups, code::JOIN, 2)?)),
    ])
}

/// The value of the first group of `code`.
fn find(groups: &[Group], code: i16) -> Option<&Data> {
    groups.iter().find(|g| g.code == code).map(|g| &g.value)
}

/// A whole number that must be present.
fn int(groups: &[Group], code: i16) -> Option<i64> {
    match find(groups, code) {
        Some(Data::Int(v)) => Some(*v),
        _ => None,
    }
}

/// An enumeration value from 0 to `max` that must be present.
fn variant(groups: &[Group], code: i16, max: u32) -> Option<u32> {
    let value = u32::try_from(int(groups, code)?).ok()?;
    (value <= max).then_some(value)
}

/// A number from 0 to `max` that may be absent; `None` when it is not one.
#[expect(clippy::option_option, reason = "invalid and absent are two answers")]
fn real(groups: &[Group], code: i16, max: f64) -> Option<Option<f64>> {
    match find(groups, code) {
        None => Some(None),
        Some(Data::Double(v)) if (0.0..=max).contains(v) => Some(Some(*v)),
        Some(_) => None,
    }
}

/// A text of up to `max` bytes that may be absent; `None` when it is not one.
#[expect(clippy::option_option, reason = "invalid and absent are two answers")]
fn text(groups: &[Group], code: i16, max: u64) -> Option<Option<String>> {
    match find(groups, code) {
        None => Some(None),
        Some(Data::Text(t)) if t.len() as u64 <= max => Some(Some(t.clone())),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid record of one style, and the same record with one group replaced.
    fn record(change: Option<Group>) -> Record {
        let mut groups = vec![
            Group::int(code::VERSION, RECORD_VERSION),
            Group::text(code::TABLE_NAME, "Mono"),
            Group::int(code::KIND, 0),
            Group::int(code::INDEX, 1),
            Group::double(code::RGBA, 0.0),
            Group::double(41, 0.5),
            Group::double(42, 1.0),
            Group::double(43, 1.0),
            Group::double(code::LINEWEIGHT, 0.35),
            Group::double(code::SCREENING, 50.0),
            Group::int(code::END, 2),
            Group::int(code::JOIN, 1),
        ];
        if let Some(change) = change {
            match groups.iter_mut().find(|g| g.code == change.code) {
                Some(group) => *group = change,
                None => groups.push(change),
            }
        }
        Record {
            handle: None,
            groups,
        }
    }

    #[test]
    fn a_damaged_record_is_not_a_table() {
        assert!(record(None).values(|_| None).is_some());
        for change in [
            Group::int(code::VERSION, 2),
            Group::text(code::TABLE_NAME, ""),
            Group::text(code::TABLE_NAME, "n".repeat(256)),
            Group::int(code::KIND, 2),
            // A named table whose style has no name.
            Group::int(code::KIND, 1),
            Group::int(code::INDEX, -1),
            Group::int(code::INDEX, 256),
            Group::double(code::RGBA, f64::NAN),
            Group::double(41, -1.0),
            Group::text(42, "1"),
            Group::int(code::COLOR_INDEX, 300),
            Group::double(code::LINEWEIGHT, 10.5),
            Group::double(code::SCREENING, 100.5),
            Group::text(code::LINETYPE, "Dashed"),
            Group::int(code::END, 3),
            Group::int(code::JOIN, -1),
        ] {
            let text = format!("{change:?}");
            assert!(record(Some(change)).values(|_| None).is_none(), "{text}");
        }
        let mut twice = record(None);
        let style: Vec<_> = twice.groups.iter().skip(3).cloned().collect();
        twice.groups.extend(style);
        assert!(twice.values(|_| None).is_none(), "a color index twice");
        twice.groups.clear();
        assert!(twice.values(|_| None).is_none(), "no groups");
    }
}
