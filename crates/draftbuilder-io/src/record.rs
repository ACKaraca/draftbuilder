//! The product's own records in a DXF file: extension records (`XRECORD`) of the root dictionary, for what
//! the format has no place for. Other applications keep or ignore them.

use std::collections::BTreeSet;

use arc_io_dxf::model::{Dictionary, DictionaryEntry, Table, XRecord};
use arc_io_dxf::{Drawing, Entity, EntityKind, Group, Object, ObjectKind, Value as Data};
use draftbuilder_model::Handle;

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

/// Adds a record for each name, wanted handle and groups of `records` to the exported `drawing`, and returns
/// the handle of each; `None` for a drawing without a root dictionary. A record keeps the handle it wants
/// when nothing else has it; another gets one above `floor` and every handle in use.
pub(crate) fn add(
    drawing: &mut Drawing,
    floor: u64,
    records: Vec<(String, Option<Handle>, Vec<Group>)>,
) -> Vec<Option<Handle>> {
    let root = drawing
        .objects
        .iter_mut()
        .position(|o| root_of(o).is_some());
    let Some(at) = root.filter(|_| !records.is_empty()) else {
        return vec![None; records.len()];
    };
    let mut used = handles(drawing);
    let mut top = used.last().copied().unwrap_or(0).max(floor);
    let owner = drawing.objects.get(at).and_then(|o| o.head.handle);
    let mut entries = Vec::new();
    let written = records
        .into_iter()
        .map(|(name, wanted, data)| {
            let kept = wanted.filter(|h| used.insert(h.value()));
            let handle = kept.or_else(|| {
                top = top.saturating_add(1);
                Handle::new(top)
            })?;
            let mut record = Object::new(ObjectKind::XRecord(XRecord {
                cloning: Some(1),
                data,
            }));
            record.head.handle = Some(arc_io_dxf::Handle(handle.value()));
            record.head.owner = owner;
            drawing.objects.push(record);
            entries.push(DictionaryEntry {
                name,
                handle: arc_io_dxf::Handle(handle.value()),
                hard_owner: true,
            });
            Some(handle)
        })
        .collect();
    if let Some(root) = drawing.objects.get_mut(at).and_then(root_of) {
        root.entries.extend(entries);
    }
    written
}

/// Takes the records whose name in the root dictionary is one of `ours` out of `drawing`, with their
/// entries, in the order of the file. An entry of such a name that leads to anything else stays.
pub(crate) fn take(
    drawing: &mut Drawing,
    ours: impl Fn(&str) -> bool,
) -> Vec<(Option<Handle>, Vec<Group>)> {
    let roots = drawing.objects.iter_mut().filter_map(root_of);
    let listed: BTreeSet<u64> = roots
        .flat_map(|d| d.entries.iter().filter(|e| ours(&e.name)))
        .map(|e| e.handle.0)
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
                records.push((Handle::new(handle), std::mem::take(&mut x.data)));
                false
            }
            _ => true,
        }
    });
    for root in drawing.objects.iter_mut().filter_map(root_of) {
        root.entries
            .retain(|e| !(ours(&e.name) && taken.contains(&e.handle.0)));
    }
    records
}

/// The value of the first group of `code`.
pub(crate) fn find(groups: &[Group], code: i16) -> Option<&Data> {
    groups.iter().find(|g| g.code == code).map(|g| &g.value)
}

/// A whole number that must be present.
pub(crate) fn int(groups: &[Group], code: i16) -> Option<i64> {
    match find(groups, code) {
        Some(Data::Int(v)) => Some(*v),
        _ => None,
    }
}
