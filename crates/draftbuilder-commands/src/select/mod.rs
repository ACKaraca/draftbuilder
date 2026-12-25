//! Selection commands (area `select`): the window, crossing, polygon and fence methods, all, last,
//! previous, filters and similar selection. Each command computes the set of objects of a space
//! (the current space by default, or any space or block definition named by `space`) with a pure
//! function of [`methods`] or [`query`], and combines it with the session's current selection by
//! `mode` ([`combine`]).
//!
//! The result becomes the session's selection through `Context::set_selection`: the current set
//! becomes the previous one, which `draftbuilder.select.previous` reads. Selection changes no
//! document state: the commands are read-only, create no undo step and no journal record. The
//! pick, highlight, pointer gestures, grips and the prompt machine are not part of this module.

pub mod candidates;
pub mod cycle;
pub mod methods;
pub mod query;

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Permission, Registry, UndoBehavior};
use arc_doc::Snapshot;
use arc_draft::types::{BLOCK, SPACE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Message, codes};
use crate::vocabulary::{Area, register_names};
use candidates::{Options, Pick};
use query::{Filter, Property, Read};

/// How a selection combines with the session's current selection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The picked objects replace the current set.
    #[default]
    Replace,
    /// The picked objects are added to the current set.
    Add,
    /// The picked objects are removed from the current set.
    Remove,
}

/// Parameters of a window or a crossing: two opposite corners.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rectangle {
    /// One corner.
    pub first: [f64; 2],
    /// The opposite corner.
    pub second: [f64; 2],
    /// The space or block definition searched; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// Parameters of a polygon method or a fence: the vertices in order.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vertices {
    /// The vertices: at least three for a polygon, at least two for a fence.
    #[schemars(length(max = 4096))]
    pub points: Vec<[f64; 2]>,
    /// The space or block definition searched; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// Parameters of the selections that take no geometry: all and last.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Everything {
    /// The space or block definition searched; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// Parameters of the previous selection: the set the caller recorded as previous.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Previous {
    /// The space or block definition the set is checked against; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// Parameters of a filter selection.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FilterParams {
    /// The filter; see the module documentation of `query`.
    pub filter: Filter,
    /// Selects the objects that do not satisfy the filter.
    #[serde(default)]
    pub invert: bool,
    /// Tests only the objects of the session's current selection.
    #[serde(default)]
    pub within_current: bool,
    /// The space or block definition searched; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// Parameters of a similar selection.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Similar {
    /// The objects whose properties are matched.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The properties that must be equal.
    #[schemars(length(min = 1, max = 7))]
    pub properties: Vec<Property>,
    /// The space or block definition searched; the current space when absent.
    #[serde(default)]
    pub space: Option<IdParam>,
    /// How the picked objects combine with the current set.
    #[serde(default)]
    pub mode: Mode,
    /// Whether objects on locked layers are picked.
    #[serde(default)]
    pub include_locked: bool,
}

/// What a selection command returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Picked {
    /// The selection after the mode combined the picked set with the current set, in order.
    pub objects: Vec<IdParam>,
    /// The number of objects the method picked, before the mode combined them.
    pub picked: u64,
    /// The count of each entity type in the selection (`line`, `circle`, ...).
    pub types: BTreeMap<String, u64>,
    /// The entities the method could not read (their display list failed), so they were not
    /// tested and are not in `objects` unless the current set holds them.
    pub skipped: u64,
}

/// The selection of `mode`: the picked objects replace `current`, are added to it, or are removed
/// from it. Added objects keep their order after the current ones, and no object appears twice.
#[must_use]
pub fn combine(current: &[ObjectId], picked: &[ObjectId], mode: Mode) -> Vec<ObjectId> {
    match mode {
        Mode::Replace => {
            let mut seen = BTreeSet::new();
            picked
                .iter()
                .copied()
                .filter(|id| seen.insert(*id))
                .collect()
        }
        Mode::Add => {
            let mut seen: BTreeSet<ObjectId> = current.iter().copied().collect();
            let mut out = current.to_vec();
            out.extend(picked.iter().copied().filter(|id| seen.insert(*id)));
            out
        }
        Mode::Remove => {
            let removed: BTreeSet<ObjectId> = picked.iter().copied().collect();
            current
                .iter()
                .copied()
                .filter(|id| !removed.contains(id))
                .collect()
        }
    }
}

/// The most objects one selection set may hold, as a command takes it (`current`, `previous`,
/// `objects`) or as the protocol keeps it for a session (`MAX_SELECTED`, 10,000).
pub const MAX_SET: usize = 10_000;

fn options(include_locked: bool) -> Options {
    Options { include_locked }
}

/// The largest set a command takes: the array-length limit of the session, and at most [`MAX_SET`].
fn set_limit(ctx: &Context<'_>) -> usize {
    usize::try_from(ctx.limits().array_length)
        .unwrap_or(usize::MAX)
        .min(MAX_SET)
}

/// The identifiers of a set argument, refused with `db.cmd.limit_exceeded` above the set limit.
fn take(ctx: &Context<'_>, list: &[IdParam]) -> Result<Vec<ObjectId>> {
    let limit = set_limit(ctx);
    if list.len() > limit {
        return Err(Error::new(codes::LIMIT_EXCEEDED).with_detail("limit", limit.to_string()));
    }
    Ok(list.iter().map(|IdParam(id)| *id).collect())
}

fn points(values: &[[f64; 2]]) -> Vec<Point2> {
    values.iter().map(|[x, y]| Point2::new(*x, *y)).collect()
}

/// The identifiers of `ids` that name an object of `snapshot`, in their order.
fn live(snapshot: &Snapshot, ids: &[ObjectId]) -> Vec<ObjectId> {
    ids.iter()
        .copied()
        .filter(|id| snapshot.resolve(*id).is_ok())
        .collect()
}

/// The space a command searches: the current space, or the space or block definition named.
fn space_of(snapshot: &Snapshot, space: Option<IdParam>) -> Result<ObjectId> {
    let Some(IdParam(id)) = space else {
        return crate::current_space(snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE));
    };
    let handle = snapshot.resolve(id)?;
    let key = snapshot.type_key(handle).map(|k| k.as_str().to_owned());
    match key.as_deref() {
        Some(SPACE) | Some(BLOCK) => Ok(id),
        _ => Err(Error::new(arc_draft::error::codes::OBJECT_WRONG_TYPE)
            .with_detail("id", id.to_string())),
    }
}

/// The result of a method: the picked objects combined with the current set by `mode`, the count
/// of each type in the result, and the entities the method could not read.
fn finish(snapshot: &Snapshot, current: &[ObjectId], pick: Pick, mode: Mode) -> Picked {
    let objects = combine(&live(snapshot, current), &pick.ids, mode);
    let reader = query::Reader::new(snapshot);
    let mut types = BTreeMap::new();
    for id in &objects {
        if let Read::Text(name) = reader.read(*id, Property::Type) {
            *types.entry(name).or_insert(0) += 1;
        }
    }
    Picked {
        objects: objects.into_iter().map(IdParam).collect(),
        picked: u64::try_from(pick.ids.len()).unwrap_or(u64::MAX),
        skipped: pick.skipped,
        types,
    }
}

/// The session's current selection: the set `mode` combines with, and `within_current` restricts to.
/// The session holds it (the invocation's own list is the caller's, not the session's).
fn current_of(ctx: &Context<'_>) -> Vec<ObjectId> {
    ctx.session().current_selection(ctx.snapshot())
}

/// Makes the picked set the session's selection (the current set becomes the previous one) and
/// returns it. A selection is session state: no journal record and no undo step.
fn commit(ctx: &mut Context<'_>, picked: Picked) -> Result<Picked> {
    ctx.set_selection(picked.objects.iter().map(|IdParam(id)| *id).collect())?;
    Ok(picked)
}

fn rectangle(ctx: &mut Context<'_>, p: Rectangle) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let corners = [
            Point2::new(p.first[0], p.first[1]),
            Point2::new(p.second[0], p.second[1]),
        ];
        let pick = methods::select_window(snapshot, space, corners, &options(p.include_locked))?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn crossing(ctx: &mut Context<'_>, p: Rectangle) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let corners = [
            Point2::new(p.first[0], p.first[1]),
            Point2::new(p.second[0], p.second[1]),
        ];
        let pick = methods::select_crossing(snapshot, space, corners, &options(p.include_locked))?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn window_polygon(ctx: &mut Context<'_>, p: Vertices) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let pick = methods::select_window_polygon(
            snapshot,
            space,
            &points(&p.points),
            &options(p.include_locked),
        )?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn crossing_polygon(ctx: &mut Context<'_>, p: Vertices) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let pick = methods::select_crossing_polygon(
            snapshot,
            space,
            &points(&p.points),
            &options(p.include_locked),
        )?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn fence(ctx: &mut Context<'_>, p: Vertices) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let pick = methods::select_fence(
            snapshot,
            space,
            &points(&p.points),
            &options(p.include_locked),
        )?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn all(ctx: &mut Context<'_>, p: Everything) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let pick = methods::select_all(snapshot, space, &options(p.include_locked))?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn last(ctx: &mut Context<'_>, p: Everything) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let pick = methods::select_last(snapshot, space, &options(p.include_locked))?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

/// The previous selection of the session, as the session kept it before the last selection.
fn previous(ctx: &mut Context<'_>, p: Previous) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let previous = ctx.session().previous_selection(snapshot);
        let pick =
            methods::select_previous(snapshot, space, &previous, &options(p.include_locked))?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

fn filter(ctx: &mut Context<'_>, p: FilterParams) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let current = current_of(ctx);
        let within = p.within_current.then(|| current.clone());
        let pick = query::select_query(
            snapshot,
            space,
            &p.filter,
            p.invert,
            within.as_deref(),
            &options(p.include_locked),
        )?;
        finish(snapshot, &current, pick, p.mode)
    };
    commit(ctx, picked)
}

fn similar(ctx: &mut Context<'_>, p: Similar) -> Result<Picked> {
    let picked = {
        let snapshot = ctx.snapshot();
        let space = space_of(snapshot, p.space)?;
        let objects = take(ctx, &p.objects)?;
        let pick = query::select_similar(
            snapshot,
            space,
            &objects,
            &p.properties,
            &options(p.include_locked),
        )?;
        finish(snapshot, &current_of(ctx), pick, p.mode)
    };
    commit(ctx, picked)
}

/// The topmost object of the current space in draw order: the product's answer for the keyword
/// `last` of object parameters (see [`crate::last_objects`]). Empty when the drawing has no model
/// space or no selectable object.
#[must_use]
pub fn last_objects(snapshot: &Snapshot) -> Vec<ObjectId> {
    crate::current_space(snapshot)
        .and_then(|space| methods::select_last(snapshot, space, &options(false)).ok())
        .map(|pick| pick.ids)
        .unwrap_or_default()
}

/// Registers one selection command: read-only, so it creates no undo step and changes no
/// document state.
fn spec<P, R>(
    id: &'static str,
    label: Message,
    description: Message,
    run: impl Fn(&mut Context<'_>, P) -> Result<R> + Send + Sync + 'static,
) -> CommandSpec
where
    P: serde::de::DeserializeOwned + JsonSchema,
    R: Serialize + JsonSchema,
{
    CommandSpec::new(id, label.message_id, description.message_id, run)
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read])
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    for spec in geometry_specs().into_iter().chain(query_specs()) {
        registry.register(spec)?;
    }
    register_names(registry, Area::Select)
}

/// The commands that pick by geometry.
fn geometry_specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.select.window",
            Message {
                message_id: "db-cmd-select-window-label",
            },
            Message {
                message_id: "db-cmd-select-window-description",
            },
            rectangle,
        ),
        spec(
            "draftbuilder.select.crossing",
            Message {
                message_id: "db-cmd-select-crossing-label",
            },
            Message {
                message_id: "db-cmd-select-crossing-description",
            },
            crossing,
        ),
        spec(
            "draftbuilder.select.window_polygon",
            Message {
                message_id: "db-cmd-select-window-polygon-label",
            },
            Message {
                message_id: "db-cmd-select-window-polygon-description",
            },
            window_polygon,
        ),
        spec(
            "draftbuilder.select.crossing_polygon",
            Message {
                message_id: "db-cmd-select-crossing-polygon-label",
            },
            Message {
                message_id: "db-cmd-select-crossing-polygon-description",
            },
            crossing_polygon,
        ),
        spec(
            "draftbuilder.select.fence",
            Message {
                message_id: "db-cmd-select-fence-label",
            },
            Message {
                message_id: "db-cmd-select-fence-description",
            },
            fence,
        ),
    ]
}

/// The commands that pick by their names, properties and the previous set.
fn query_specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.select.all",
            Message {
                message_id: "db-cmd-select-all-label",
            },
            Message {
                message_id: "db-cmd-select-all-description",
            },
            all,
        ),
        spec(
            "draftbuilder.select.last",
            Message {
                message_id: "db-cmd-select-last-label",
            },
            Message {
                message_id: "db-cmd-select-last-description",
            },
            last,
        ),
        spec(
            "draftbuilder.select.previous",
            Message {
                message_id: "db-cmd-select-previous-label",
            },
            Message {
                message_id: "db-cmd-select-previous-description",
            },
            previous,
        ),
        spec(
            "draftbuilder.select.filter",
            Message {
                message_id: "db-cmd-select-filter-label",
            },
            Message {
                message_id: "db-cmd-select-filter-description",
            },
            filter,
        ),
        spec(
            "draftbuilder.select.similar",
            Message {
                message_id: "db-cmd-select-similar-label",
            },
            Message {
                message_id: "db-cmd-select-similar-description",
            },
            similar,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use arc_base::id::Identifier;

    use super::*;

    fn id(n: u128) -> ObjectId {
        ObjectId::from_u128(n)
    }

    #[test]
    fn replace_takes_the_picked_set_once_each() {
        let (a, b) = (id(1), id(2));
        assert_eq!(combine(&[a], &[b, b], Mode::Replace), vec![b]);
    }

    #[test]
    fn add_appends_the_new_objects_after_the_current_ones() {
        let (a, b, c) = (id(1), id(2), id(3));
        assert_eq!(combine(&[a, b], &[b, c], Mode::Add), vec![a, b, c]);
    }

    #[test]
    fn remove_keeps_the_current_order_without_the_picked_objects() {
        let (a, b, c) = (id(1), id(2), id(3));
        assert_eq!(combine(&[a, b, c], &[b], Mode::Remove), vec![a, c]);
        assert_eq!(combine(&[a], &[], Mode::Remove), vec![a]);
    }
}
