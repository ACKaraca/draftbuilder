//! LAYOUT (`draftbuilder.layout.edit`) and MVIEW (`draftbuilder.viewport.create`), area `plot`: the
//! sheets of a drawing and the windows on them that show the model space at a scale. LAYOUT also makes a
//! layout, or the model space, the space the other commands work in ([`current`]).
//!
//! Layouts and viewports are the foundation's (`arc-draft`). The rows of the capability document, with
//! what the commands support, are in `docs/architecture/overview.md`.

use arc_base::math::Point2;
use arc_base::{Dimension, Error, ObjectId, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};

use arc_doc::{FieldPath, Header, Snapshot, StoredForeign, Value};
use arc_draft::display::{DisplayOptions, Lists, Primitive, Shape, space_list_with_links};
use arc_draft::layout::{LAYOUT, VIEWPORT, settings, sheet_size, viewport};
use arc_draft::types::{ENTITIES, SPACE, SpaceKind, SpaceUnit, defaults, table};
use arc_draft_dxf::fields::name_of;
use arc_geom::Aabb2;
use draftbuilder_model::database::FORMAT;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{done, keyword_of, machine, option, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::fold::fold;
use crate::layer::valid_name;
use crate::plot::{
    MARGIN_MM, OPTION_ALL, OPTION_FIT, OPTION_WINDOW, Orientation, Paper, corner_prompt,
    orientation_prompt, paper_prompt, window,
};
use crate::text::{invalid, text};

/// The session key of the name of the layout last made or used.
const NAME: &str = "draftbuilder.remembered.layout";

/// Parameters of `draftbuilder.layout.edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutParams {
    /// What to do.
    pub operation: LayoutOperation,
}

/// What `draftbuilder.layout.edit` does.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutOperation {
    /// Makes an empty layout in millimeters, with 10 mm margins.
    New {
        /// The name, unique among the layouts without regard to case.
        #[schemars(length(min = 1, max = 255))]
        name: String,
        /// The paper size; A4 when absent.
        #[serde(default)]
        paper: Paper,
        /// The orientation; landscape when absent.
        #[serde(default)]
        orientation: Orientation,
    },
    /// Gives a layout another name.
    Rename {
        /// The present name.
        #[schemars(length(min = 1, max = 255))]
        name: String,
        /// The new name.
        #[schemars(length(min = 1, max = 255))]
        new_name: String,
    },
    /// Deletes a layout with its viewports and everything drawn on it.
    Delete {
        /// The name.
        #[schemars(length(min = 1, max = 255))]
        name: String,
    },
    /// Makes a layout the current space, or the model space with the name `Model`.
    Set {
        /// The name.
        #[schemars(length(min = 1, max = 255))]
        name: String,
    },
}

/// The result of `draftbuilder.layout.edit`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LayoutResult {
    /// The space of the layout, or the model space that was made current.
    pub space: IdParam,
}

/// Parameters of `draftbuilder.viewport.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewportParams {
    /// The name of the layout.
    #[schemars(length(min = 1, max = 255))]
    pub layout: String,
    /// Two opposite corners on the sheet, in the unit of the layout from the lower left corner of the
    /// paper; the area inside the margins when absent.
    #[serde(default)]
    pub sheet: Option<[[f64; 2]; 2]>,
    /// Two opposite corners in the model space, whose middle is shown in the middle of the viewport;
    /// everything drawn when absent.
    #[serde(default)]
    pub window: Option<[[f64; 2]; 2]>,
    /// The drawing length one paper length stands for, both in one unit: 100 is 1:100. The window
    /// fitted to the viewport when absent.
    #[serde(default)]
    pub scale: Option<f64>,
}

/// The result of `draftbuilder.viewport.create`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewportResult {
    /// The new viewport.
    pub id: IdParam,
    /// The drawing length one paper length stands for.
    pub scale: f64,
}

const LABEL: Message = Message {
    message_id: "db-cmd-layout-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-layout-description",
};
const ACTION: Message = Message {
    message_id: "db-cmd-layout-action",
};
const OPTION_NEW: Message = Message {
    message_id: "db-cmd-layout-option-new",
};
const OPTION_RENAME: Message = Message {
    message_id: "db-cmd-layout-option-rename",
};
const OPTION_DELETE: Message = Message {
    message_id: "db-cmd-layout-option-delete",
};
const OPTION_SET: Message = Message {
    message_id: "db-cmd-layout-option-set",
};
const OPTION_SHEET: Message = Message {
    message_id: "db-cmd-viewport-create-option-sheet",
};
const NAME_PROMPT: Message = Message {
    message_id: "db-cmd-layout-name",
};
const NEW_NAME: Message = Message {
    message_id: "db-cmd-layout-new-name",
};
const VIEWPORT_LABEL: Message = Message {
    message_id: "db-cmd-viewport-create-label",
};
const VIEWPORT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-viewport-create-description",
};
const VIEWPORT_AREA: Message = Message {
    message_id: "db-cmd-viewport-create-area",
};
const VIEWPORT_SCALE: Message = Message {
    message_id: "db-cmd-viewport-create-scale",
};

/// The spaces of the layouts of the drawing.
pub(crate) fn layouts(snapshot: &Snapshot) -> impl Iterator<Item = ObjectId> + '_ {
    let spaces = snapshot.iter_type(SPACE).into_iter().flatten();
    spaces
        .filter(|(_, object)| {
            object.values.get(table::SPACE_KIND)
                == Some(&Some(Value::Enum(SpaceKind::Layout as u32)))
        })
        .map(|(_, object)| object.id)
}

/// The name of the model space among the layouts, as in drawing files.
pub const MODEL_NAME: &str = "Model";

/// The `record_kind` and the `source_id` of the row that keeps the current layout.
const RECORD_KIND: &str = "space";
const CURRENT: &str = "*current*";

fn current_row(snapshot: &Snapshot) -> Option<&StoredForeign> {
    snapshot.foreign_rows().map(AsRef::as_ref).find(|row| {
        row.source_format == FORMAT
            && row.record_kind == RECORD_KIND
            && row.source_id.as_deref() == Some(CURRENT)
    })
}

/// The space of the current layout; `None` while the model space is current, also when the layout
/// that was current no longer exists.
#[must_use]
pub fn current(snapshot: &Snapshot) -> Option<ObjectId> {
    // Without a layout there is nothing to look up: the rows of a large drawing are many.
    if !any(snapshot) {
        return None;
    }
    let row = current_row(snapshot)?;
    let id: ObjectId = std::str::from_utf8(&row.data).ok()?.parse().ok()?;
    layouts(snapshot).find(|space| *space == id)
}

/// Makes a window draw the whole space again, for a change of a row that decides what it shows. The events
/// of a document list changed objects, not rows: with its name written again the model space is listed, also
/// on undo and redo.
pub(crate) fn draw_again(ctx: &mut Context<'_>) -> Result<()> {
    let model =
        crate::model_space(ctx.snapshot()).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let name = name_of(ctx.snapshot(), Some(model)).map(Value::String);
    ctx.txn()?.modify(model, FieldPath::new("name"), name)
}

/// Makes the layout `space`, or the model space, the current space. A document change, so undo
/// returns to the space a change was made in.
fn set_current(ctx: &mut Context<'_>, space: Option<ObjectId>) -> Result<()> {
    if current(ctx.snapshot()) == space {
        return Ok(());
    }
    let row = current_row(ctx.snapshot()).map(|row| row.id);
    let stored = |id, space: ObjectId| StoredForeign {
        id,
        source_format: FORMAT.to_owned(),
        record_kind: RECORD_KIND.to_owned(),
        source_id: Some(CURRENT.to_owned()),
        data: space.to_string().into_bytes(),
        ..StoredForeign::default()
    };
    draw_again(ctx)?;
    let txn = ctx.txn()?;
    match (row, space) {
        (Some(id), Some(space)) => txn.set_foreign(stored(id, space)),
        (None, Some(space)) => txn.add_foreign(stored(0, space)).map(drop),
        (Some(id), None) => txn.remove_foreign(id),
        (None, None) => Ok(()),
    }
}

/// The name of the current layout; `None` while the model space is current.
#[must_use]
pub fn current_name(snapshot: &Snapshot) -> Option<String> {
    name_of(snapshot, Some(current(snapshot)?))
}

/// The names of the layouts: those of an opened file in its order, then the others as they were made.
// shortcut: the order is that of the storage, so a new layout takes the place of a deleted one; store the
// order of the tabs when they can be moved.
#[must_use]
pub fn names(snapshot: &Snapshot) -> Vec<String> {
    let name = |id| name_of(snapshot, Some(id));
    layouts(snapshot).filter_map(name).collect()
}

/// Whether the drawing has a layout.
pub(crate) fn any(snapshot: &Snapshot) -> bool {
    layouts(snapshot).next().is_some()
}

fn find(snapshot: &Snapshot, name: &str) -> Option<ObjectId> {
    layouts(snapshot)
        .find(|id| name_of(snapshot, Some(*id)).is_some_and(|n| fold(&n) == fold(name)))
}

/// The space of the layout with the name, compared without regard to case.
///
/// # Errors
///
/// `db.cmd.layout_unknown` when no layout has it.
pub(crate) fn named(snapshot: &Snapshot, name: &str) -> Result<ObjectId> {
    find(snapshot, name).ok_or_else(|| Error::new(codes::LAYOUT_UNKNOWN).with_detail("name", name))
}

/// Checks a name for the layout `except`, or for a new one. No layout takes the name of the model
/// space.
fn check_name(snapshot: &Snapshot, name: &str, except: Option<ObjectId>) -> Result<()> {
    if !valid_name(name) {
        return Err(Error::new(codes::NAME_INVALID).with_detail("name", name));
    }
    let found = find(snapshot, name);
    if fold(name) == fold(MODEL_NAME) || (found.is_some() && found != except) {
        return Err(Error::new(codes::NAME_TAKEN).with_detail("name", name));
    }
    Ok(())
}

/// Remembers the layout for the prompts. A full settings store never fails the command.
pub(crate) fn remember(ctx: &mut Context<'_>, name: &str) {
    let _ = ctx.set_setting(NAME, serde_json::json!(name));
}

/// The prompt for the name of a layout of the drawing, offering the current one, else the one used
/// last.
pub(crate) fn name_prompt(state: &PromptState<'_>) -> Prompt {
    let prompt = Prompt::new("layout", NAME_PROMPT.message_id, text(1));
    let last = current_name(state.snapshot)
        .or_else(|| {
            let used = state.setting(NAME)?.as_str()?.to_owned();
            find(state.snapshot, &used).map(|_| used)
        })
        .or_else(|| {
            let first = layouts(state.snapshot).next()?;
            name_of(state.snapshot, Some(first))
        });
    match last {
        Some(name) => prompt.with_default(PromptInput::Text(name)),
        None => prompt,
    }
}

fn set(values: &mut [Option<Value>], index: usize, value: Value) {
    if let Some(slot) = values.get_mut(index) {
        *slot = Some(value);
    }
}

fn owned_by(owner: ObjectId) -> Header {
    Header {
        owner: Some(owner),
        ..Header::default()
    }
}

/// Makes the space and the settings of an empty layout.
fn create(
    ctx: &mut Context<'_>,
    name: &str,
    paper: Paper,
    orientation: Orientation,
) -> Result<ObjectId> {
    let mut space = defaults(ctx.snapshot().registry(), SPACE);
    set(&mut space, table::NAME, Value::String(name.to_owned()));
    set(
        &mut space,
        table::SPACE_KIND,
        Value::Enum(SpaceKind::Layout as u32),
    );
    set(
        &mut space,
        table::SPACE_UNIT,
        Value::Enum(SpaceUnit::Millimeter.code()),
    );
    let mut sheet = defaults(ctx.snapshot().registry(), LAYOUT);
    let (short, long) = paper.sides();
    set(
        &mut sheet,
        settings::PAPER_NAME,
        Value::String(paper.name().to_owned()),
    );
    set(&mut sheet, settings::PAPER_WIDTH, Value::F64(short));
    set(&mut sheet, settings::PAPER_HEIGHT, Value::F64(long));
    let turned = match orientation {
        Orientation::Portrait => arc_draft::layout::Orientation::Portrait,
        Orientation::Landscape => arc_draft::layout::Orientation::Landscape,
    };
    set(
        &mut sheet,
        settings::ORIENTATION,
        Value::Enum(turned as u32),
    );
    for margin in [
        settings::MARGIN_LEFT,
        settings::MARGIN_BOTTOM,
        settings::MARGIN_RIGHT,
        settings::MARGIN_TOP,
    ] {
        set(&mut sheet, margin, Value::F64(MARGIN_MM));
    }
    let (id, sheet_id): (ObjectId, ObjectId) = (ctx.new_id(), ctx.new_id());
    let txn = ctx.txn()?;
    txn.create(SPACE, id, Header::default(), space)?;
    txn.create(LAYOUT, sheet_id, owned_by(id), sheet)?;
    Ok(id)
}

/// The objects of the types that the space `owner` holds.
pub(crate) fn held(snapshot: &Snapshot, types: &[&str], owner: ObjectId) -> Vec<ObjectId> {
    let all = types.iter().filter_map(|key| snapshot.iter_type(key).ok());
    all.flatten()
        .filter(|(_, object)| object.header.owner == Some(owner))
        .map(|(_, object)| object.id)
        .collect()
}

fn edit(ctx: &mut Context<'_>, p: LayoutParams) -> Result<LayoutResult> {
    let snapshot = ctx.snapshot().clone();
    let space = match p.operation {
        LayoutOperation::New {
            name,
            paper,
            orientation,
        } => {
            check_name(&snapshot, &name, None)?;
            let space = create(ctx, &name, paper, orientation)?;
            remember(ctx, &name);
            space
        }
        LayoutOperation::Rename { name, new_name } => {
            let space = named(&snapshot, &name)?;
            check_name(&snapshot, &new_name, Some(space))?;
            let value = Some(Value::String(new_name.clone()));
            ctx.txn()?.modify(space, FieldPath::new("name"), value)?;
            remember(ctx, &new_name);
            space
        }
        LayoutOperation::Delete { name } => {
            let space = named(&snapshot, &name)?;
            let entities = held(&snapshot, ENTITIES, space);
            for id in &entities {
                arc_draft::lock::check_entity(&snapshot, *id)?;
            }
            let parts = held(&snapshot, &[VIEWPORT, LAYOUT], space);
            let txn = ctx.txn()?;
            for id in entities.into_iter().chain(parts).chain([space]) {
                txn.delete(id)?;
            }
            space
        }
        LayoutOperation::Set { name } if fold(&name) == fold(MODEL_NAME) => {
            set_current(ctx, None)?;
            crate::model_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?
        }
        LayoutOperation::Set { name } => {
            let space = named(&snapshot, &name)?;
            set_current(ctx, Some(space))?;
            remember(ctx, &name);
            space
        }
    };
    Ok(LayoutResult {
        space: IdParam(space),
    })
}

/// The box around everything the space draws; `None` when nothing in it has an extent.
fn extents(snapshot: &Snapshot, space: ObjectId) -> Result<Option<Aabb2>> {
    let options = DisplayOptions {
        annotation_scale: crate::annotation::shown(snapshot, Some(space)),
        ..DisplayOptions::default()
    };
    let links = crate::links::of(snapshot);
    let list = space_list_with_links(snapshot, Lists::Direct, links.as_ref(), space, &options)?;
    Ok(box_of(&list.primitives))
}

/// The box around `primitives`; `None` when none has an extent.
pub(crate) fn box_of(primitives: &[Primitive]) -> Option<Aabb2> {
    let boxes = primitives.iter().filter_map(|p| match &p.shape {
        Shape::Point(at) => Some(Aabb2::from_points([at])),
        Shape::Stroke { curve, .. } => curve.bounding_box(),
        Shape::Fill(outline) => Some(outline.bounding_box()),
        Shape::Region(region) => region
            .parts()
            .iter()
            .map(|part| part.outer().bounding_box())
            .reduce(|a, b| a.union(&b)),
        Shape::Mask(_) => None,
        Shape::Image(image) => Some(image.boundary.bounding_box()),
        Shape::Glyphs {
            glyphs, placement, ..
        } => {
            let points: Vec<Point2> = glyphs.iter().map(|g| placement * g.position).collect();
            (!points.is_empty()).then(|| Aabb2::from_points(&points))
        }
    });
    boxes.reduce(|a, b| a.union(&b))
}

/// The two corners of the paper of the layout `space`, in its unit.
#[must_use]
pub fn paper(snapshot: &Snapshot, space: ObjectId) -> Option<[[f64; 2]; 2]> {
    let sheet = *held(snapshot, &[LAYOUT], space).first()?;
    let object = snapshot.get(snapshot.resolve(sheet).ok()?).ok()?;
    let (width, height) = sheet_size(&object.values);
    Some([[0.0, 0.0], [width, height]])
}

/// The rectangle inside the margins of the layout `space`, in its unit.
fn printable(snapshot: &Snapshot, space: ObjectId) -> Result<[Point2; 2]> {
    let sheet = held(snapshot, &[LAYOUT], space);
    let id = sheet
        .first()
        .ok_or_else(|| Error::new(codes::LAYOUT_UNKNOWN))?;
    let object = snapshot.get(snapshot.resolve(*id)?)?;
    let (width, height) = sheet_size(&object.values);
    let margin = |index| arc_draft::types::f64_at(&object.values, index).unwrap_or(0.0);
    Ok([
        Point2::new(
            margin(settings::MARGIN_LEFT),
            margin(settings::MARGIN_BOTTOM),
        ),
        Point2::new(
            width - margin(settings::MARGIN_RIGHT),
            height - margin(settings::MARGIN_TOP),
        ),
    ])
}

pub(crate) fn unit_of(snapshot: &Snapshot, space: ObjectId) -> Result<SpaceUnit> {
    let object = snapshot.get(snapshot.resolve(space)?)?;
    Ok(match object.values.get(table::SPACE_UNIT) {
        Some(Some(Value::Enum(code))) => SpaceUnit::of(*code).unwrap_or(SpaceUnit::Unitless),
        _ => SpaceUnit::Unitless,
    })
}

fn create_viewport(ctx: &mut Context<'_>, p: ViewportParams) -> Result<ViewportResult> {
    let snapshot = ctx.snapshot().clone();
    let model = crate::model_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let layout = named(&snapshot, &p.layout)?;
    let [low, high] = match p.sheet {
        Some(corners) => window("sheet", corners)?,
        None => printable(&snapshot, layout)?,
    };
    let (width, height) = (high.x - low.x, high.y - low.y);
    let shown = match p.window {
        Some(corners) => {
            let [a, b] = window("window", corners)?;
            Aabb2::from_corners(a, b)
        }
        None => extents(&snapshot, model)?.ok_or_else(|| Error::new(codes::NOTHING_DRAWN))?,
    };
    let (from, to) = (shown.min(), shown.max());
    let ratio = match p.scale {
        Some(n) if n.is_finite() && n > 0.0 => n.recip(),
        Some(_) => return Err(invalid("scale")),
        None => {
            let factor = unit_of(&snapshot, model)?.factor_to(unit_of(&snapshot, layout)?);
            // A drawing without a width or a height is fitted by its other side.
            let side = |paper: f64, drawing: f64| paper / (drawing * factor);
            side(width, to.x - from.x).min(side(height, to.y - from.y))
        }
    };
    if !(ratio.is_finite() && ratio > 0.0) {
        return Err(invalid("scale"));
    }
    let mut values = defaults(snapshot.registry(), VIEWPORT);
    set(&mut values, viewport::MODEL, Value::Reference(model));
    set(
        &mut values,
        viewport::CENTER,
        Value::Point2(low + (high - low) / 2.0),
    );
    set(&mut values, viewport::WIDTH, Value::F64(width));
    set(&mut values, viewport::HEIGHT, Value::F64(height));
    set(
        &mut values,
        viewport::VIEW_CENTER,
        Value::Point2(from + (to - from) / 2.0),
    );
    set(&mut values, viewport::SCALE, Value::F64(ratio));
    // A fitted scale is none that an object has: the viewport shows the current one.
    let annotation = match p.scale {
        Some(_) => ratio,
        None => crate::annotation::shown(&snapshot, Some(model)),
    };
    set(
        &mut values,
        viewport::ANNOTATION_SCALE,
        Value::F64(annotation),
    );
    let id: ObjectId = ctx.new_id();
    ctx.txn()?.create(VIEWPORT, id, owned_by(layout), values)?;
    remember(ctx, &p.layout);
    Ok(ViewportResult {
        id: IdParam(id),
        scale: ratio.recip(),
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let word = |key| state.answer(key).and_then(keyword_of);
    let typed = |key| match state.answer(key) {
        Some(PromptInput::Text(value)) => Some(value),
        _ => None,
    };
    let Some(action) = word("action") else {
        let words = [
            option("new", OPTION_NEW, Some('n')),
            option("rename", OPTION_RENAME, Some('r')),
            option("delete", OPTION_DELETE, Some('d')),
            option("set", OPTION_SET, Some('s')),
        ];
        return Ok(Step::Ask(
            Prompt::new("action", ACTION.message_id, Accept::keywords(words))
                .with_default(PromptInput::Keyword("new".to_owned())),
        ));
    };
    let new_name = || Step::Ask(Prompt::new("new_name", NEW_NAME.message_id, text(1)));
    if action == "new" {
        let Some(name) = typed("new_name") else {
            return Ok(new_name());
        };
        let Some(paper) = word("paper") else {
            return Ok(paper_prompt());
        };
        let Some(orientation) = word("orientation") else {
            return Ok(orientation_prompt());
        };
        return done(serde_json::json!({"operation": {
            "action": action, "name": name, "paper": paper, "orientation": orientation
        }}));
    }
    let Some(name) = typed("layout") else {
        return Ok(Step::Ask(name_prompt(state)));
    };
    if action == "delete" || action == "set" {
        return done(serde_json::json!({"operation": {"action": action, "name": name}}));
    }
    match typed("new_name") {
        Some(to) => {
            done(serde_json::json!({"operation": {"action": action, "name": name, "new_name": to}}))
        }
        None => Ok(new_name()),
    }
}

fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("layout", PromptInput::Text(name))
            if fold(name) == fold(MODEL_NAME)
                && state.answer("action").and_then(keyword_of) == Some("set") =>
        {
            Ok(())
        }
        ("layout", PromptInput::Text(name)) => named(state.snapshot, name).map(|_| ()),
        ("new_name", PromptInput::Text(name)) => {
            let except = match state.answer("layout") {
                Some(PromptInput::Text(present)) => find(state.snapshot, present),
                _ => None,
            };
            check_name(state.snapshot, name, except)
        }
        _ => Ok(()),
    }
}

fn viewport_next(state: &PromptState<'_>) -> Result<Step> {
    // On a layout the viewport goes there, and the corners of the pointer lie on the sheet.
    let on = current_name(state.snapshot);
    let layout = match (&on, state.answer("layout")) {
        (Some(name), _) | (None, Some(PromptInput::Text(name))) => name,
        _ => return Ok(Step::Ask(name_prompt(state))),
    };
    let corner = |key| state.answer(key).and_then(|input| point_of(state, input));
    let corners = match state.answer("area").and_then(keyword_of) {
        None => {
            let words = [
                option("all", OPTION_ALL, Some('a')),
                match on {
                    Some(_) => option("sheet", OPTION_SHEET, Some('s')),
                    None => option("window", OPTION_WINDOW, Some('w')),
                },
            ];
            return Ok(Step::Ask(
                Prompt::new("area", VIEWPORT_AREA.message_id, Accept::keywords(words))
                    .with_default(PromptInput::Keyword("all".to_owned())),
            ));
        }
        Some("window" | "sheet") => match (corner("corner"), corner("other_corner")) {
            (None, _) => return Ok(corner_prompt(false)),
            (_, None) => return Ok(corner_prompt(true)),
            (Some(a), Some(b)) => Some([[a.x, a.y], [b.x, b.y]]),
        },
        Some(_) => None,
    };
    let scale = match state.answer("scale") {
        Some(PromptInput::Number(n)) => Some(n.value()),
        Some(_) => None,
        None => {
            let accept = Accept::number(Dimension::NONE);
            return Ok(Step::Ask(
                Prompt::new("scale", VIEWPORT_SCALE.message_id, accept)
                    .or(Accept::keywords([option("fit", OPTION_FIT, Some('f'))]))
                    .with_default(PromptInput::Keyword("fit".to_owned())),
            ));
        }
    };
    let area = if on.is_some() { "sheet" } else { "window" };
    done(serde_json::json!({"layout": layout, area: corners, "scale": scale}))
}

fn viewport_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("layout", PromptInput::Text(name)) => named(state.snapshot, name).map(|_| ()),
        _ => crate::plot::check(state, prompt, input),
    }
}

/// The commands of the module.
pub(crate) fn specs() -> [CommandSpec; 2] {
    [
        spec("draftbuilder.layout.edit", LABEL, DESCRIPTION, edit)
            .with_prompt(machine(next, check)),
        spec(
            "draftbuilder.viewport.create",
            VIEWPORT_LABEL,
            VIEWPORT_DESCRIPTION,
            create_viewport,
        )
        .with_prompt(machine(viewport_next, viewport_check)),
    ]
}
