//! The objects of the drawing as a routine sees them: group codes and values, as in a DXF file.
//!
//! A group is `[code, value]`. A point is one group with a list, `[10, [x, y, z]]`, and an angle is in
//! radians. An attribute of a block reference, and the record that ends the attributes, are named by the
//! reference and their number: `<reference>/2`.

use std::collections::{BTreeMap, VecDeque};

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{Context, Invocation, Invoker, Registry, Session};
use arc_doc::{Snapshot, Value as Stored};
use arc_draft::types::{BLOCK, LAYER, LINETYPE, entity};
use arc_draft_dxf::fields::{Reader, name_of};
use arc_draft_dxf::object::{ObjectReader, change_object, create_object};
use arc_io_dxf::{Group, PreservedRecord, Value as Item, ValueKind, value_kind};
use draftbuilder_model::{Database, Handle};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::filter::Filter;
use super::{protocol, text_of};
use crate::error::{Message, codes};
use crate::layout::{MODEL_NAME, layouts};
use crate::precision::ucs;
use crate::script::{PICK_TOLERANCE, Place};
use crate::select::candidates::{Options, Pick, entities_of};
use crate::select::methods;

const WRITE: &str = "draftbuilder.routine.object_write";
const MAKE: &str = "draftbuilder.routine.object_make";
const LABEL: Message = Message {
    message_id: "db-routine-object-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-routine-object-description",
};

/// Groups that say where an object is stored. They are not its own.
const PLACE: [i16; 3] = [5, 67, 410];

/// A record as it is sent: its type and its groups.
type Sent = (String, Vec<(i16, Value)>);

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WriteParams {
    /// The object.
    object: String,
    /// The record that is replaced: 0 is the object's own.
    part: usize,
    /// The new record.
    record: Sent,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MakeParams {
    /// The record of the object and those of its vertices or attributes.
    records: Vec<Sent>,
}

#[derive(Serialize, JsonSchema)]
struct Made {
    /// The object.
    object: String,
}

pub(super) fn invalid(code: i16) -> Error {
    Error::new(codes::ROUTINE_GROUP).with_arg("group", i64::from(code))
}

/// Whether `code` starts a point, whose other coordinates have the codes 10 and 20 above it.
fn is_point(code: i16) -> bool {
    matches!(code, 10..=18 | 110..=112 | 210 | 1010..=1013)
}

fn is_angle(code: i16) -> bool {
    (50..=58).contains(&code)
}

/// Whether the value names another record, which exists only in a file.
fn is_handle(code: i16) -> bool {
    matches!(code, 105 | 320..=369 | 390..=399)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u32>> = text.chars().map(|c| c.to_digit(16)).collect();
    let digits = digits.filter(|d| d.len().is_multiple_of(2))?;
    digits
        .chunks_exact(2)
        .map(|pair| u8::try_from(pair[0] * 16 + pair[1]).ok())
        .collect()
}

/// The groups as they are sent.
pub(super) fn sent(groups: &[Group]) -> Vec<(i16, Value)> {
    let mut out = Vec::new();
    let mut rest = groups.iter().peekable();
    while let Some(group) = rest.next() {
        let code = group.code;
        let value = match &group.value {
            Item::Text(text) => json!(text),
            Item::Int(n) => json!(n),
            Item::Bool(yes) => json!(i32::from(*yes)),
            Item::Bytes(bytes) => json!(hex(bytes)),
            Item::Double(n) if is_angle(code) => json!(n.to_radians()),
            Item::Double(n) if is_point(code) => {
                let mut point = vec![*n];
                for step in [10, 20] {
                    let next = rest.next_if(|g| g.code == code + step);
                    if let Some(Item::Double(n)) = next.map(|g| &g.value) {
                        point.push(*n);
                    }
                }
                json!(point)
            }
            Item::Double(n) => json!(n),
        };
        out.push((code, value));
    }
    out
}

fn typed(code: i16, value: &Value) -> Result<Group> {
    let number = || value.as_f64().ok_or_else(|| invalid(code));
    let text = || value.as_str().ok_or_else(|| invalid(code));
    let value = match value_kind(code).ok_or_else(|| invalid(code))? {
        ValueKind::Text => Item::Text(text()?.to_owned()),
        ValueKind::Bytes => Item::Bytes(unhex(text()?).ok_or_else(|| invalid(code))?),
        ValueKind::Double if is_angle(code) => Item::Double(number()?.to_degrees()),
        ValueKind::Double => Item::Double(number()?),
        ValueKind::Bool => Item::Bool(number()? != 0.0),
        _ => {
            let number = number()?;
            // A whole number that a routine computed as a real one.
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the value is whole and small"
            )]
            let whole = (number.fract() == 0.0 && number.abs() < 1e15).then_some(number as i64);
            Item::Int(whole.ok_or_else(|| invalid(code))?)
        }
    };
    Ok(Group { code, value })
}

/// The record that `sent` describes, without the groups that say where it is stored.
fn record((kind, groups): &Sent) -> Result<PreservedRecord> {
    let mut out = Vec::new();
    for (code, value) in groups {
        let extended = *code >= 1000;
        if !extended && (PLACE.contains(code) || is_handle(*code)) {
            continue;
        }
        let Value::Array(point) = value else {
            out.push(typed(*code, value)?);
            continue;
        };
        // The vertices of this type are plane; routines often give them a height.
        let most = if kind.eq_ignore_ascii_case("LWPOLYLINE") && *code == 10 {
            2
        } else {
            3
        };
        if !is_point(*code) || !(2..=3).contains(&point.len()) {
            return Err(invalid(*code));
        }
        for (step, part) in [0, 10, 20].into_iter().zip(point).take(most) {
            out.push(typed(code + step, part)?);
        }
    }
    Ok(PreservedRecord {
        kind: kind.to_uppercase(),
        groups: out,
    })
}

fn split_extended(mut groups: Vec<Group>) -> (Vec<Group>, Vec<Group>) {
    let at = groups.iter().position(|g| g.code == 1001);
    let extended = groups.split_off(at.unwrap_or(groups.len()));
    (groups, extended)
}

/// The extended data `old` with the applications of `new` replaced. One without values is removed.
fn merge_extended(old: Vec<Group>, new: Vec<Group>) -> Vec<Group> {
    fn applications(groups: Vec<Group>) -> Vec<Vec<Group>> {
        let mut out: Vec<Vec<Group>> = Vec::new();
        for group in groups {
            match out.last_mut() {
                Some(last) if group.code != 1001 => last.push(group),
                _ => out.push(vec![group]),
            }
        }
        out
    }
    let name = |data: &Vec<Group>| data.first().and_then(Group::as_text).map(str::to_lowercase);
    let new = applications(new);
    let kept = applications(old)
        .into_iter()
        .filter(|data| !new.iter().any(|n| name(n) == name(data)));
    let mut all: Vec<Vec<Group>> = kept.collect();
    all.extend(new.iter().filter(|data| data.len() > 1).cloned());
    all.concat()
}

fn counts(groups: &[Group]) -> BTreeMap<i16, usize> {
    let mut out = BTreeMap::new();
    for group in groups {
        *out.entry(group.code).or_default() += 1;
    }
    out
}

/// The groups `old` changed to `new`. A code that `new` does not have stays as it is, so a routine may
/// give only what it changes.
fn merge(kind: &str, old: Vec<Group>, new: Vec<Group>) -> Vec<Group> {
    let (old, old_extended) = split_extended(old);
    let (new, new_extended) = split_extended(new);
    let (before, after) = (counts(&old), counts(&new));
    let same = before
        .iter()
        .all(|(code, n)| after.get(code).is_none_or(|m| m == n));
    let mut out = if same {
        // The n-th group of a code takes the n-th value: the order of the record stays.
        let mut values: BTreeMap<i16, VecDeque<Group>> = BTreeMap::new();
        let mut added = Vec::new();
        for group in new {
            if before.contains_key(&group.code) {
                values.entry(group.code).or_default().push_back(group);
            } else {
                added.push(group);
            }
        }
        let changed = old.into_iter().map(|group| {
            let next = values.get_mut(&group.code).and_then(VecDeque::pop_front);
            next.unwrap_or(group)
        });
        added.into_iter().chain(changed).collect()
    } else {
        // Vertices were added or removed. Their widths and bulges belong to them, the rest is kept.
        let vertex = |code| kind == "LWPOLYLINE" && matches!(code, 40..=42 | 91);
        let kept = old.into_iter().filter(|g| {
            before.get(&g.code) == Some(&1) && !after.contains_key(&g.code) && !vertex(g.code)
        });
        kept.chain(new).collect::<Vec<_>>()
    };
    if !new_extended.is_empty() {
        out.extend(merge_extended(old_extended, new_extended));
    }
    out
}

fn write(ctx: &mut Context<'_>, p: WriteParams) -> Result<Made> {
    let id: ObjectId = p.object.parse().map_err(|_| protocol())?;
    let snapshot = ctx.snapshot().clone();
    crate::modify::refuse_locked(&snapshot, &[id])?;
    let new = record(&p.record)?;
    // The extended data costs a scan of the document, so it is read only to be changed.
    let extended = p.part == 0 && new.groups.iter().any(|g| g.code == 1001);
    let mut records = ObjectReader::new(&snapshot).read(id, None, extended)?;
    let old = records.get_mut(p.part).ok_or_else(protocol)?;
    if old.kind != new.kind {
        return Err(invalid(0));
    }
    old.groups = merge(&new.kind, std::mem::take(&mut old.groups), new.groups);
    change_object(ctx, id, &records)?;
    Ok(Made { object: p.object })
}

/// The groups of the current layer, color, linetype and the like that `record` does not name.
fn current(snapshot: &Snapshot, record: &mut PreservedRecord) {
    if record.groups.iter().all(|g| g.code != 8) {
        let layer = name_of(snapshot, crate::settings::current_layer(snapshot));
        let layer = layer.unwrap_or_else(|| "0".to_owned());
        record.groups.insert(0, Group::text(8, layer));
    }
}

fn make(ctx: &mut Context<'_>, p: MakeParams) -> Result<Made> {
    let snapshot = ctx.snapshot().clone();
    let space = crate::current_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let mut records = p.records.iter().map(record).collect::<Result<Vec<_>>>()?;
    for record in &mut records {
        current(&snapshot, record);
    }
    let id = create_object(ctx, space, &records)?;
    Ok(Made {
        object: id.to_string(),
    })
}

/// The objects in the order they are drawn, by the space or block that holds them.
struct Lists {
    revision: u64,
    lists: BTreeMap<ObjectId, Vec<ObjectId>>,
    places: BTreeMap<ObjectId, (ObjectId, usize)>,
    handles: Option<Database>,
}

impl Lists {
    fn list(&mut self, snapshot: &Snapshot, owner: ObjectId) -> &[ObjectId] {
        let places = &mut self.places;
        self.lists.entry(owner).or_insert_with(|| {
            let order = |id: ObjectId| {
                let object = snapshot.get(snapshot.resolve(id).ok()?).ok()?;
                match object.values.get(entity::DRAW_ORDER) {
                    Some(Some(Stored::I64(order))) => Some(*order),
                    _ => None,
                }
            };
            let mut ids = entities_of(snapshot, owner);
            ids.sort_by_cached_key(|id| (order(*id), *id));
            places.extend(ids.iter().enumerate().map(|(at, id)| (*id, (owner, at))));
            ids
        })
    }

    /// The first object of `owner` at `from` or after it that still exists.
    fn first(&mut self, snapshot: &Snapshot, owner: ObjectId, from: usize) -> Option<ObjectId> {
        let list = self.list(snapshot, owner).get(from..)?;
        list.iter()
            .copied()
            .find(|id| snapshot.resolve(*id).is_ok())
    }
}

/// The model space and the spaces of the layouts.
fn spaces(snapshot: &Snapshot) -> Vec<ObjectId> {
    let model = crate::model_space(snapshot);
    model.into_iter().chain(layouts(snapshot)).collect()
}

fn owner_of(snapshot: &Snapshot, id: ObjectId) -> Option<ObjectId> {
    let object = snapshot.get(snapshot.resolve(id).ok()?).ok()?;
    object.header.owner
}

/// The groups that say which space holds the objects of `owner`; none in a block.
fn place_groups(snapshot: &Snapshot, owner: Option<ObjectId>) -> Vec<Group> {
    if owner == crate::model_space(snapshot) {
        return vec![Group::text(410, MODEL_NAME)];
    }
    let layout = owner.filter(|owner| layouts(snapshot).any(|space| space == *owner));
    match name_of(snapshot, layout) {
        Some(name) => vec![Group::int(67, 1), Group::text(410, name)],
        None => Vec::new(),
    }
}

/// What a run keeps about the objects.
pub(super) struct Objects {
    registry: Registry,
    lists: Option<Lists>,
    /// The objects that the routine selected last.
    selected: Vec<ObjectId>,
}

impl Objects {
    pub(super) fn new() -> Self {
        let mut registry = Registry::new();
        // The two identifiers differ, which is all that a registry refuses.
        let _ = registry.register(crate::modify::spec(WRITE, LABEL, DESCRIPTION, write));
        let _ = registry.register(crate::modify::spec(MAKE, LABEL, DESCRIPTION, make));
        Self {
            registry,
            lists: None,
            selected: Vec::new(),
        }
    }

    fn lists(&mut self, snapshot: &Snapshot) -> &mut Lists {
        let revision = snapshot.revision();
        if self.lists.as_ref().is_some_and(|l| l.revision != revision) {
            self.lists = None;
        }
        self.lists.get_or_insert_with(|| Lists {
            revision,
            lists: BTreeMap::new(),
            places: BTreeMap::new(),
            handles: None,
        })
    }

    /// Runs a command that keeps the order of the other objects, so that a loop over the objects that
    /// changes them does not list them again each time.
    fn run(
        &mut self,
        place: Place<'_>,
        session: &Session,
        own: bool,
        invocation: (&str, Value),
    ) -> Result<Value> {
        let before = place.document.snapshot().revision();
        let invocation = Invocation {
            seed: place.seed,
            ..Invocation::new(invocation.0, invocation.1)
        };
        let registry = if own { &self.registry } else { place.registry };
        let outcome = Invoker::new(registry).invoke(place.document, session, invocation)?;
        if let Some(lists) = self.lists.as_mut().filter(|l| l.revision == before) {
            lists.revision = place.document.snapshot().revision();
        }
        Ok(outcome.value)
    }

    /// The object `name` and the number of its record; `None` when it does not exist any more.
    fn named(snapshot: &Snapshot, name: &str) -> Result<Option<(ObjectId, usize)>> {
        let (id, part) = name.split_once('/').unwrap_or((name, "0"));
        let id: ObjectId = id.parse().map_err(|_| protocol())?;
        let part = part.parse().map_err(|_| protocol())?;
        Ok(snapshot.resolve(id).is_ok().then_some((id, part)))
    }

    fn read(&mut self, snapshot: &Snapshot, name: &str, extended: bool) -> Result<Value> {
        let Some((id, part)) = Self::named(snapshot, name)? else {
            return Ok(Value::Null);
        };
        let lists = self.lists(snapshot);
        let handles = lists.handles.get_or_insert_with(|| Database::of(snapshot));
        let handle = handles.handle_of(id).map(|h| arc_io_dxf::Handle(h.value()));
        let mut records = ObjectReader::new(snapshot).read(id, handle, extended)?;
        if part >= records.len() {
            return Ok(Value::Null);
        }
        let record = records.swap_remove(part);
        let mut groups = place_groups(snapshot, owner_of(snapshot, id));
        groups.extend(record.groups);
        Ok(json!([record.kind, sent(&groups)]))
    }

    fn next(&mut self, snapshot: &Snapshot, name: Option<&str>) -> Result<Option<String>> {
        let spaces = spaces(snapshot);
        let mut after = 0;
        if let Some(name) = name {
            let (id, part) = name.split_once('/').unwrap_or((name, "0"));
            let id: ObjectId = id.parse().map_err(|_| protocol())?;
            let part: usize = part.parse().map_err(|_| protocol())?;
            if snapshot.resolve(id).is_ok()
                && crate::modify::entity_key(snapshot, id)? == arc_draft::types::BLOCK_REF
            {
                let records = ObjectReader::new(snapshot).read(id, None, false)?;
                if part + 1 < records.len() {
                    return Ok(Some(format!("{id}/{}", part + 1)));
                }
            }
            let lists = self.lists(snapshot);
            if let Some(owner) = owner_of(snapshot, id) {
                lists.list(snapshot, owner);
            }
            let Some((owner, at)) = lists.places.get(&id).copied() else {
                return Ok(None);
            };
            if let Some(next) = lists.first(snapshot, owner, at + 1) {
                return Ok(Some(next.to_string()));
            }
            let Some(space) = spaces.iter().position(|space| *space == owner) else {
                return Ok(None);
            };
            after = space + 1;
        }
        let lists = self.lists(snapshot);
        let next = spaces
            .iter()
            .skip(after)
            .find_map(|space| lists.first(snapshot, *space, 0));
        Ok(next.map(|id| id.to_string()))
    }

    fn last(&mut self, snapshot: &Snapshot) -> Option<ObjectId> {
        let space = crate::current_space(snapshot)?;
        let list = self.lists(snapshot).list(snapshot, space);
        list.iter()
            .rev()
            .copied()
            .find(|id| snapshot.resolve(*id).is_ok())
    }

    fn pick(
        &mut self,
        snapshot: &Snapshot,
        session: &Session,
        params: &Value,
    ) -> Result<Vec<ObjectId>> {
        let space =
            crate::current_space(snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
        let transform = ucs::plane_transform(snapshot)?;
        let points: Vec<[f64; 2]> = match params.get("points") {
            Some(points) => serde_json::from_value(points.clone()).map_err(|_| protocol())?,
            None => Vec::new(),
        };
        let points: Vec<Point2> = points
            .into_iter()
            .map(|[x, y]| transform.apply(x, y))
            .map(|(x, y)| Point2::new(x, y))
            .collect();
        let corners = || <[Point2; 2]>::try_from(points.as_slice()).map_err(|_| protocol());
        let locked = Options {
            include_locked: true,
        };
        let ids = |pick: Result<Pick>| pick.map(|pick| pick.ids);
        match text_of(params, "method")? {
            "everything" => {
                let mut all = Vec::new();
                for space in spaces(snapshot) {
                    all.extend_from_slice(self.lists(snapshot).list(snapshot, space));
                }
                all.retain(|id| snapshot.resolve(*id).is_ok());
                Ok(all)
            }
            "objects" => serde_json::from_value(params["objects"].clone()).map_err(|_| protocol()),
            "previous" => {
                let mut ids = self.selected.clone();
                ids.retain(|id| snapshot.resolve(*id).is_ok());
                Ok(ids)
            }
            "current" => Ok(session.current_selection(snapshot)),
            "all" => ids(methods::select_all(snapshot, space, &locked)),
            "last" => ids(methods::select_last(snapshot, space, &locked)),
            "window" => ids(methods::select_window(snapshot, space, corners()?, &locked)),
            "crossing" => ids(methods::select_crossing(
                snapshot,
                space,
                corners()?,
                &locked,
            )),
            "window_polygon" => ids(methods::select_window_polygon(
                snapshot, space, &points, &locked,
            )),
            "crossing_polygon" => ids(methods::select_crossing_polygon(
                snapshot, space, &points, &locked,
            )),
            "fence" => ids(methods::select_fence(snapshot, space, &points, &locked)),
            "point" => {
                let at = points.first().ok_or_else(protocol)?;
                let t = PICK_TOLERANCE;
                let corners = [
                    Point2::new(at.x - t, at.y - t),
                    Point2::new(at.x + t, at.y + t),
                ];
                let found = ids(methods::select_crossing(snapshot, space, corners, &locked))?;
                Ok(found.last().copied().into_iter().collect())
            }
            _ => Err(protocol()),
        }
    }

    fn select(
        &mut self,
        snapshot: &Snapshot,
        session: &Session,
        params: &Value,
    ) -> Result<Vec<ObjectId>> {
        let filter = match params.get("filter") {
            Some(filter) => Some(Filter::of(
                serde_json::from_value(filter.clone()).map_err(|_| protocol())?,
            )?),
            None => None,
        };
        let mut ids = self.pick(snapshot, session, params)?;
        if let Some(filter) = filter {
            let mut reader = ObjectReader::new(snapshot);
            let mut spaces: BTreeMap<Option<ObjectId>, Vec<Group>> = BTreeMap::new();
            let mut kept = Vec::new();
            for id in ids {
                let owner = owner_of(snapshot, id);
                let place = spaces
                    .entry(owner)
                    .or_insert_with(|| place_groups(snapshot, owner));
                let records = reader.read(id, None, filter.extended)?;
                let Some(record) = records.into_iter().next() else {
                    continue;
                };
                let mut groups = place.clone();
                groups.push(Group::text(0, record.kind));
                groups.extend(record.groups);
                if filter.holds(&sent(&groups)) {
                    kept.push(id);
                }
            }
            ids = kept;
        }
        self.selected.clone_from(&ids);
        Ok(ids)
    }

    /// The groups of the definition `name` of a table; `None` when there is none.
    fn definition(&mut self, snapshot: &Snapshot, table: &str, name: &str) -> Result<Value> {
        let Some(id) = definitions(snapshot, table)
            .into_iter()
            .find(|(_, own)| own.to_lowercase() == name.to_lowercase())
            .map(|(id, _)| id)
        else {
            return Ok(Value::Null);
        };
        let object = snapshot.get(snapshot.resolve(id)?)?;
        let key = definition_type(table).unwrap_or_default();
        let r = Reader::new(snapshot.registry(), key, &object.values);
        let own = name_of(snapshot, Some(id)).unwrap_or_default();
        let mut groups = vec![(2, json!(own))];
        match table {
            "LAYER" => {
                let index = match r.get("color") {
                    Some(Stored::Color(color)) => match color.source {
                        Some(arc_doc::ColorSource::Indexed(n)) => i64::from(n),
                        _ => 7,
                    },
                    _ => 7,
                };
                let sign = if r.bool_or("on", true) { 1 } else { -1 };
                let flags = i32::from(r.bool_or("frozen", false))
                    + 4 * i32::from(r.bool_or("locked", false));
                let linetype = match r.get("linetype") {
                    Some(Stored::Reference(id)) => name_of(snapshot, Some(*id)),
                    _ => None,
                };
                let linetype = linetype.unwrap_or_else(|| "Continuous".to_owned());
                groups.extend([
                    (70, json!(flags)),
                    (62, json!(sign * index)),
                    (6, json!(linetype)),
                    (290, json!(i32::from(r.bool_or("plottable", true)))),
                ]);
            }
            "STYLE" => {
                let flags = 4 * i32::from(r.bool_or("vertical", false));
                let font = match r.get("font") {
                    Some(Stored::String(font)) => font.to_string(),
                    _ => String::new(),
                };
                groups.extend([
                    (70, json!(flags)),
                    (40, json!(r.f64_or("height", 0.0))),
                    (41, json!(r.f64_or("width_factor", 1.0))),
                    (50, json!(r.f64_or("oblique", 0.0))),
                    (3, json!(font)),
                ]);
            }
            "BLOCK" => {
                groups.push((70, json!(0)));
                if let Some(Stored::Point2(base)) = r.get("base_point") {
                    groups.push((10, json!([base.x, base.y, 0.0])));
                }
                if let Some(first) = self.lists(snapshot).first(snapshot, id, 0) {
                    groups.push((-2, json!(first.to_string())));
                }
            }
            _ => groups.push((70, json!(0))),
        }
        Ok(json!([table, groups]))
    }

    /// Answers a request about the objects; `None` when `method` is not one.
    pub(super) fn answer(
        &mut self,
        place: Place<'_>,
        session: &Session,
        method: &str,
        params: &Value,
    ) -> Result<Option<Value>> {
        let snapshot = &place.document.snapshot();
        Ok(Some(match method {
            "object.read" => {
                let extended = params["extended"] == true;
                self.read(snapshot, text_of(params, "object")?, extended)?
            }
            "object.write" => {
                let Some((id, part)) = Self::named(snapshot, text_of(params, "object")?)? else {
                    return Ok(Some(Value::Bool(false)));
                };
                let params =
                    json!({"object": id.to_string(), "part": part, "record": params["record"]});
                self.run(place, session, true, (WRITE, params))?;
                Value::Bool(true)
            }
            "object.make" if is_layer(params) => self.make_layer(place, session, params)?,
            "object.make" => {
                let params = json!({"records": params["records"]});
                let made = self.run(place, session, true, (MAKE, params))?;
                self.made(&place.document.snapshot(), &made["object"]);
                made["object"].clone()
            }
            "object.erase" => match Self::named(snapshot, text_of(params, "object")?)? {
                Some((id, 0)) => {
                    let params = json!({"objects": [id.to_string()]});
                    let erase = ("draftbuilder.modify.erase", params);
                    self.run(place, session, false, erase)?;
                    Value::Bool(true)
                }
                _ => Value::Bool(false),
            },
            "object.next" => json!(self.next(snapshot, params["object"].as_str())?),
            "object.last" => json!(self.last(snapshot).map(|id| id.to_string())),
            "object.find" => {
                let handle = Handle::from_hex(text_of(params, "handle")?);
                let lists = self.lists(snapshot);
                let handles = lists.handles.get_or_insert_with(|| Database::of(snapshot));
                json!(
                    handle
                        .and_then(|h| handles.object_of(h))
                        .map(|id| id.to_string())
                )
            }
            "object.select" => {
                let ids = self.select(snapshot, session, params)?;
                ids.iter().map(ToString::to_string).collect()
            }
            "table.names" => {
                let table = text_of(params, "table")?.to_uppercase();
                let names = definitions(snapshot, &table).into_iter();
                names.map(|(_, name)| name).collect()
            }
            "table.read" => {
                let table = text_of(params, "table")?.to_uppercase();
                self.definition(snapshot, &table, text_of(params, "name")?)?
            }
            _ => return Ok(None),
        }))
    }

    /// Makes the layer that a record describes; null when there is one of its name.
    fn make_layer(&mut self, place: Place<'_>, session: &Session, params: &Value) -> Result<Value> {
        let (_, groups): Sent =
            serde_json::from_value(params["records"][0].clone()).map_err(|_| protocol())?;
        let value = |code: i16| {
            let found = groups.iter().find(|(own, _)| *own == code);
            found.map(|(_, value)| value)
        };
        let name = value(2).and_then(Value::as_str).ok_or_else(|| invalid(2))?;
        let names = definitions(&place.document.snapshot(), "LAYER");
        if names
            .iter()
            .any(|(_, own)| own.to_lowercase() == name.to_lowercase())
        {
            return Ok(Value::Null);
        }
        let mut layer = json!({"name": name});
        if let Some(color) = value(62) {
            layer["color"] = color.clone();
        }
        if let Some(linetype) = value(6) {
            layer["linetype"] = linetype.clone();
        }
        let create = ("draftbuilder.layer.create", layer);
        let made = self.run(place, session, false, create)?;
        Ok(made["layers"][0].clone())
    }

    /// Adds a new object to the end of its list.
    fn made(&mut self, snapshot: &Snapshot, object: &Value) {
        let id: Option<ObjectId> = object.as_str().and_then(|id| id.parse().ok());
        let Some((id, owner)) = id.and_then(|id| Some((id, owner_of(snapshot, id)?))) else {
            return;
        };
        if let Some(lists) = &mut self.lists
            && let Some(list) = lists.lists.get_mut(&owner)
        {
            lists.places.insert(id, (owner, list.len()));
            list.push(id);
        }
    }
}

fn is_layer(params: &Value) -> bool {
    let kind = params["records"][0][0].as_str();
    kind.is_some_and(|kind| kind.eq_ignore_ascii_case("LAYER"))
}

/// The type of the definitions of a table.
fn definition_type(table: &str) -> Option<&'static str> {
    Some(match table {
        "LAYER" => LAYER,
        "LTYPE" => LINETYPE,
        "STYLE" => arc_draft::style::TEXT_STYLE,
        "DIMSTYLE" => arc_draft::style::DIM_STYLE,
        "BLOCK" => BLOCK,
        _ => return None,
    })
}

/// The definitions of a table, by name; none for a table that the drawing does not have.
fn definitions(snapshot: &Snapshot, table: &str) -> Vec<(ObjectId, String)> {
    let objects = definition_type(table).and_then(|key| snapshot.iter_type(key).ok());
    objects
        .into_iter()
        .flatten()
        .filter_map(|(_, object)| Some((object.id, name_of(snapshot, Some(object.id))?)))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test code")]

    use super::*;

    #[test]
    fn a_change_keeps_what_it_does_not_name() {
        let groups = |list: Value| {
            let sent: Sent = (
                "LWPOLYLINE".to_owned(),
                serde_json::from_value(list).unwrap(),
            );
            record(&sent).unwrap().groups
        };
        let old = json!([
            [8, "0"],
            [90, 2],
            [70, 0],
            [10, [0.0, 0.0]],
            [42, 0.5],
            [10, [1.0, 0.0]],
            [42, 0.0]
        ]);
        let changed =
            |new: Value| json!(sent(&merge("LWPOLYLINE", groups(old.clone()), groups(new))));
        // Only the layer, and a color that the object did not have.
        assert_eq!(
            changed(json!([[8, "A"], [62, 1]])),
            json!([
                [62, 1],
                [8, "A"],
                [90, 2],
                [70, 0],
                [10, [0.0, 0.0]],
                [42, 0.5],
                [10, [1.0, 0.0]],
                [42, 0.0]
            ])
        );
        // Another number of vertices: their bulges are not mixed with the old ones.
        assert_eq!(
            changed(json!([[90, 1], [10, [5.0, 5.0, 9.0]]])),
            json!([[8, "0"], [70, 0], [90, 1], [10, [5.0, 5.0]]])
        );
        // The data of one application; the other one stays.
        let old = groups(json!([[1001, "A"], [1000, "x"], [1001, "B"], [1070, 1]]));
        let new = groups(json!([[1001, "a"], [1010, [1, 2, 3]]]));
        assert_eq!(
            json!(sent(&merge("LINE", old, new))),
            json!([[1001, "B"], [1070, 1], [1001, "a"], [1010, [1.0, 2.0, 3.0]]])
        );
    }
}
