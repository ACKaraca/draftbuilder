//! The property panel: what the selected entities are, their layer and appearance as choices, what
//! their curves measure, and the values their type adds. A change of the layer or the appearance runs
//! `draftbuilder.property.change`, any other `core.draft.entity.modify`.

use std::f64::consts::PI;

use arc_app::shell::{Action, Panel, PanelContext};
use arc_base::{DisplayUnits, ObjectId};
use arc_doc::schema::{EnumVariant, FieldDecl};
use arc_doc::{Bound, ColorSource, Snapshot, Value, ValueType};
use arc_draft::types::{By, ENTITIES, LAYER, LINETYPE, MAX_LINEWEIGHT_MM, entity, enum_at};
use arc_draft_dxf::fields::{Reader, name_of};
use arc_ui::egui::{ScrollArea, Ui};
use arc_ui::{GridContext, Intent, Localize, PropertyGrid, PropertyModel, PropertyObject};
use draftbuilder_commands::precision::inquiry::measures;
use serde_json::{Value as Json, json};

/// The command that changes the layer and the appearance.
const CHANGE: &str = "draftbuilder.property.change";
/// The command that sets one field of entities.
const MODIFY: &str = "core.draft.entity.modify";

/// The most entities the panel reads; a larger selection shows its first ones.
const MAX_SHOWN: usize = 2000;
/// The most layers or linetypes a choice lists.
const MAX_CHOICES: usize = 512;

/// The lineweights the choice offers, in millimeters.
const WEIGHTS: &[f64] = &[
    0.0, 0.05, 0.09, 0.13, 0.15, 0.18, 0.2, 0.25, 0.3, 0.35, 0.4, 0.5, 0.53, 0.6, 0.7, 0.8, 0.9,
    1.0, 1.06, 1.2, 1.4, 1.58, 2.0, 2.11,
];
/// The named index colors, 1 to 7.
const COLORS: &[&str] = &[
    "red",
    "yellow",
    "green",
    "cyan",
    "blue",
    "magenta",
    "foreground",
];
/// The fields that hold an angle in radians; the panel shows degrees.
const ANGLES: &[&str] = &["rotation", "angle"];
/// The fields of a type the panel shows besides its geometry, in order. References show their name.
const DETAILS: &[&str] = &[
    "content",
    "text_override",
    "style",
    "height",
    "width",
    "halign",
    "valign",
    "attachment",
    "block",
    "pattern",
    "scale",
    "angle",
    "rotation",
    "annotative",
    "continuous_pattern",
    "frame",
];
/// A choice that names data of the drawing carries this mark; its text is shown as it is.
const DATA: char = '=';

/// A message of the panel.
struct Message {
    message_id: &'static str,
}

const NONE: Message = Message {
    message_id: "draftbuilder-prop-none",
};

/// The message of every group, field, choice and entity type the panel shows.
const LABELS: &[(&str, Message)] = &[
    (
        "general",
        Message {
            message_id: "draftbuilder-prop-general",
        },
    ),
    (
        "geometry",
        Message {
            message_id: "draftbuilder-prop-geometry",
        },
    ),
    (
        "details",
        Message {
            message_id: "draftbuilder-prop-details",
        },
    ),
    (
        "kind",
        Message {
            message_id: "draftbuilder-prop-kind",
        },
    ),
    (
        "count",
        Message {
            message_id: "draftbuilder-prop-count",
        },
    ),
    (
        "layer",
        Message {
            message_id: "draftbuilder-prop-layer",
        },
    ),
    (
        "color",
        Message {
            message_id: "draftbuilder-prop-color",
        },
    ),
    (
        "linetype",
        Message {
            message_id: "draftbuilder-prop-linetype",
        },
    ),
    (
        "linetype_scale",
        Message {
            message_id: "draftbuilder-prop-linetype-scale",
        },
    ),
    (
        "lineweight",
        Message {
            message_id: "draftbuilder-prop-lineweight",
        },
    ),
    (
        "transparency",
        Message {
            message_id: "draftbuilder-prop-transparency",
        },
    ),
    (
        "start",
        Message {
            message_id: "draftbuilder-prop-start",
        },
    ),
    (
        "end",
        Message {
            message_id: "draftbuilder-prop-end",
        },
    ),
    (
        "center",
        Message {
            message_id: "draftbuilder-prop-center",
        },
    ),
    (
        "radius",
        Message {
            message_id: "draftbuilder-prop-radius",
        },
    ),
    (
        "length",
        Message {
            message_id: "draftbuilder-prop-length",
        },
    ),
    (
        "area",
        Message {
            message_id: "draftbuilder-prop-area",
        },
    ),
    (
        "position",
        Message {
            message_id: "draftbuilder-prop-position",
        },
    ),
    (
        "content",
        Message {
            message_id: "draftbuilder-prop-content",
        },
    ),
    (
        "style",
        Message {
            message_id: "draftbuilder-prop-style",
        },
    ),
    (
        "height",
        Message {
            message_id: "draftbuilder-prop-height",
        },
    ),
    (
        "width",
        Message {
            message_id: "draftbuilder-prop-width",
        },
    ),
    (
        "rotation",
        Message {
            message_id: "draftbuilder-prop-rotation",
        },
    ),
    (
        "halign",
        Message {
            message_id: "draftbuilder-prop-halign",
        },
    ),
    (
        "valign",
        Message {
            message_id: "draftbuilder-prop-valign",
        },
    ),
    (
        "attachment",
        Message {
            message_id: "draftbuilder-prop-attachment",
        },
    ),
    (
        "annotative",
        Message {
            message_id: "draftbuilder-prop-annotative",
        },
    ),
    (
        "text_override",
        Message {
            message_id: "draftbuilder-prop-text-override",
        },
    ),
    (
        "block",
        Message {
            message_id: "draftbuilder-prop-block",
        },
    ),
    (
        "pattern",
        Message {
            message_id: "draftbuilder-prop-pattern",
        },
    ),
    (
        "scale",
        Message {
            message_id: "draftbuilder-prop-scale",
        },
    ),
    (
        "angle",
        Message {
            message_id: "draftbuilder-prop-angle",
        },
    ),
    (
        "continuous_pattern",
        Message {
            message_id: "draftbuilder-prop-continuous-pattern",
        },
    ),
    (
        "frame",
        Message {
            message_id: "draftbuilder-prop-frame",
        },
    ),
    (
        "by_layer",
        Message {
            message_id: "draftbuilder-prop-by-layer",
        },
    ),
    (
        "by_block",
        Message {
            message_id: "draftbuilder-prop-by-block",
        },
    ),
    (
        "custom",
        Message {
            message_id: "draftbuilder-prop-custom",
        },
    ),
    (
        "red",
        Message {
            message_id: "draftbuilder-prop-red",
        },
    ),
    (
        "yellow",
        Message {
            message_id: "draftbuilder-prop-yellow",
        },
    ),
    (
        "green",
        Message {
            message_id: "draftbuilder-prop-green",
        },
    ),
    (
        "cyan",
        Message {
            message_id: "draftbuilder-prop-cyan",
        },
    ),
    (
        "blue",
        Message {
            message_id: "draftbuilder-prop-blue",
        },
    ),
    (
        "magenta",
        Message {
            message_id: "draftbuilder-prop-magenta",
        },
    ),
    (
        "foreground",
        Message {
            message_id: "draftbuilder-prop-foreground",
        },
    ),
    (
        "left",
        Message {
            message_id: "draftbuilder-prop-left",
        },
    ),
    (
        "right",
        Message {
            message_id: "draftbuilder-prop-right",
        },
    ),
    (
        "baseline",
        Message {
            message_id: "draftbuilder-prop-baseline",
        },
    ),
    (
        "bottom",
        Message {
            message_id: "draftbuilder-prop-bottom",
        },
    ),
    (
        "middle",
        Message {
            message_id: "draftbuilder-prop-middle",
        },
    ),
    (
        "top",
        Message {
            message_id: "draftbuilder-prop-top",
        },
    ),
    (
        "top_left",
        Message {
            message_id: "draftbuilder-prop-top-left",
        },
    ),
    (
        "top_center",
        Message {
            message_id: "draftbuilder-prop-top-center",
        },
    ),
    (
        "top_right",
        Message {
            message_id: "draftbuilder-prop-top-right",
        },
    ),
    (
        "middle_left",
        Message {
            message_id: "draftbuilder-prop-middle-left",
        },
    ),
    (
        "middle_center",
        Message {
            message_id: "draftbuilder-prop-middle-center",
        },
    ),
    (
        "middle_right",
        Message {
            message_id: "draftbuilder-prop-middle-right",
        },
    ),
    (
        "bottom_left",
        Message {
            message_id: "draftbuilder-prop-bottom-left",
        },
    ),
    (
        "bottom_center",
        Message {
            message_id: "draftbuilder-prop-bottom-center",
        },
    ),
    (
        "bottom_right",
        Message {
            message_id: "draftbuilder-prop-bottom-right",
        },
    ),
    (
        "core.draft.point",
        Message {
            message_id: "draftbuilder-kind-point",
        },
    ),
    (
        "core.draft.line",
        Message {
            message_id: "draftbuilder-kind-line",
        },
    ),
    (
        "core.draft.ray",
        Message {
            message_id: "draftbuilder-kind-ray",
        },
    ),
    (
        "core.draft.construction_line",
        Message {
            message_id: "draftbuilder-kind-construction-line",
        },
    ),
    (
        "core.draft.circle",
        Message {
            message_id: "draftbuilder-kind-circle",
        },
    ),
    (
        "core.draft.arc",
        Message {
            message_id: "draftbuilder-kind-arc",
        },
    ),
    (
        "core.draft.ellipse",
        Message {
            message_id: "draftbuilder-kind-ellipse",
        },
    ),
    (
        "core.draft.elliptical_arc",
        Message {
            message_id: "draftbuilder-kind-elliptical-arc",
        },
    ),
    (
        "core.draft.polyline",
        Message {
            message_id: "draftbuilder-kind-polyline",
        },
    ),
    (
        "core.draft.spline",
        Message {
            message_id: "draftbuilder-kind-spline",
        },
    ),
    (
        "core.draft.block_ref",
        Message {
            message_id: "draftbuilder-kind-block-ref",
        },
    ),
    (
        "core.draft.image",
        Message {
            message_id: "draftbuilder-kind-image",
        },
    ),
    (
        "core.draft.wipeout",
        Message {
            message_id: "draftbuilder-kind-wipeout",
        },
    ),
    (
        "core.draft.external_ref",
        Message {
            message_id: "draftbuilder-kind-external-ref",
        },
    ),
    (
        "core.draft.text",
        Message {
            message_id: "draftbuilder-kind-text",
        },
    ),
    (
        "core.draft.rich_text",
        Message {
            message_id: "draftbuilder-kind-rich-text",
        },
    ),
    (
        "core.draft.dimension",
        Message {
            message_id: "draftbuilder-kind-dimension",
        },
    ),
    (
        "core.draft.leader",
        Message {
            message_id: "draftbuilder-kind-leader",
        },
    ),
    (
        "core.draft.multileader",
        Message {
            message_id: "draftbuilder-kind-multileader",
        },
    ),
    (
        "core.draft.hatch",
        Message {
            message_id: "draftbuilder-kind-hatch",
        },
    ),
    (
        "core.draft.table",
        Message {
            message_id: "draftbuilder-kind-table",
        },
    ),
    (
        "core.draft.array",
        Message {
            message_id: "draftbuilder-kind-array",
        },
    ),
];

/// The text of the group, field, choice or entity type `name`.
fn label(localize: &dyn Localize, name: &str) -> String {
    if let Some(data) = name.strip_prefix(DATA) {
        return data.to_owned();
    }
    LABELS
        .iter()
        .find(|(key, _)| *key == name)
        .and_then(|(_, message)| localize.message(message.message_id, &[]))
        .unwrap_or_else(|| name.to_owned())
}

/// The choices of the drawing: names marked as data, the source choices first.
struct Choices {
    layers: Vec<String>,
    linetypes: Vec<String>,
}

fn names(snapshot: &Snapshot, key: &str) -> Vec<String> {
    let mut names: Vec<String> = snapshot
        .iter_type(key)
        .map(|objects| {
            objects
                .filter_map(|(_, object)| name_of(snapshot, Some(object.id)))
                .take(MAX_CHOICES)
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

impl Choices {
    fn of(snapshot: &Snapshot) -> Self {
        let mut linetypes = names(snapshot, LINETYPE);
        // DXF tables may hold the two sources as names.
        linetypes.retain(|n| !["bylayer", "byblock"].contains(&n.to_lowercase().as_str()));
        if !linetypes.iter().any(|n| n.eq_ignore_ascii_case(CONTINUOUS)) {
            linetypes.insert(0, CONTINUOUS.to_owned());
        }
        Self {
            layers: names(snapshot, LAYER),
            linetypes,
        }
    }
}

/// The name of the linetype without a pattern.
const CONTINUOUS: &str = "Continuous";

fn variants(names: impl Iterator<Item = String>) -> ValueType {
    ValueType::Enum(
        (0..)
            .zip(names)
            .map(|(code, name)| EnumVariant::new(name, code))
            .collect(),
    )
}

/// A choice among the two sources, `own` values and, for a value outside them, `custom`.
fn sourced(own: impl Iterator<Item = String>) -> ValueType {
    let sources = ["by_layer", "by_block"].map(str::to_owned);
    variants(sources.into_iter().chain(own).chain(["custom".to_owned()]))
}

/// The code of a choice of [`sourced`] with `count` own values: `own` is the position of the
/// entity's own value among them.
fn code(by: By, own: Option<usize>, count: usize) -> Option<Value> {
    let at = match by {
        By::Layer => 0,
        By::Block => 1,
        By::Object => 2 + own.unwrap_or(count),
    };
    u32::try_from(at).ok().map(Value::Enum)
}

/// The rows of one entity: the declarations the grid draws, their values and the read-only ones.
#[derive(Default)]
struct Rows {
    fields: Vec<FieldDecl>,
    values: Vec<Option<Value>>,
    read_only: Vec<String>,
}

impl Rows {
    fn add(&mut self, group: &str, name: &str, value_type: ValueType, value: Option<Value>) {
        self.fields
            .push(FieldDecl::new(name, value_type).in_aspect(group));
        self.values.push(value);
    }

    fn text(&mut self, group: &str, name: &str, text: String) {
        self.add(group, name, ValueType::String, Some(Value::String(text)));
        self.read_only.push(name.to_owned());
    }
}

/// The layer and the appearance of the entity with `values`.
fn general(rows: &mut Rows, snapshot: &Snapshot, values: &[Option<Value>], choices: &Choices) {
    const GROUP: &str = "general";
    let data = |name: &String| format!("{DATA}{name}");
    let by = |index| By::of(enum_at(values, index));
    let name = |index: usize| match values.get(index) {
        Some(Some(Value::Reference(id))) => name_of(snapshot, Some(*id)),
        _ => None,
    };
    let real = |index: usize| match values.get(index) {
        Some(Some(Value::F64(v))) => Some(*v),
        _ => None,
    };
    let layer = name(entity::LAYER).unwrap_or_else(|| "0".to_owned());
    let at = choices.layers.iter().position(|n| *n == layer);
    let code_of = |at: Option<usize>| at.and_then(|at| u32::try_from(at).ok()).map(Value::Enum);
    rows.add(
        GROUP,
        "layer",
        variants(choices.layers.iter().map(data)),
        code_of(at),
    );
    let index = match values.get(entity::COLOR) {
        Some(Some(Value::Color(color))) => match color.source {
            Some(ColorSource::Indexed(index)) => usize::from(index).checked_sub(1),
            _ => None,
        },
        _ => None,
    };
    rows.add(
        GROUP,
        "color",
        sourced(COLORS.iter().map(|&n| n.to_owned())),
        code(
            by(entity::COLOR_BY),
            index.filter(|i| *i < COLORS.len()),
            COLORS.len(),
        ),
    );
    let linetype = name(entity::LINETYPE).unwrap_or_else(|| CONTINUOUS.to_owned());
    let own = choices.linetypes.iter().position(|n| *n == linetype);
    rows.add(
        GROUP,
        "linetype",
        sourced(choices.linetypes.iter().map(data)),
        code(by(entity::LINETYPE_BY), own, choices.linetypes.len()),
    );
    let scale = real(entity::LINETYPE_SCALE).unwrap_or(1.0);
    rows.add(
        GROUP,
        "linetype_scale",
        ValueType::F64,
        Some(Value::F64(scale)),
    );
    let weight = real(entity::LINEWEIGHT).unwrap_or(0.0);
    let own = WEIGHTS.iter().position(|w| w.total_cmp(&weight).is_eq());
    rows.add(
        GROUP,
        "lineweight",
        sourced(WEIGHTS.iter().map(|w| format!("{DATA}{w:.2}"))),
        code(by(entity::LINEWEIGHT_BY), own, WEIGHTS.len()),
    );
    let transparency = match by(entity::TRANSPARENCY_BY) {
        By::Object => real(entity::TRANSPARENCY),
        _ => None,
    };
    rows.add(
        GROUP,
        "transparency",
        ValueType::F64,
        transparency.map(Value::F64),
    );
    if let Some(field) = rows.fields.last_mut() {
        field.bound = Some(Bound::Real { min: 0.0, max: 1.0 });
    }
}

/// The rows of entity `id`, when it is one.
fn rows(
    snapshot: &Snapshot,
    id: ObjectId,
    choices: &Choices,
    localize: &dyn Localize,
) -> Option<Rows> {
    let handle = snapshot.resolve(id).ok()?;
    let key = snapshot.type_key(handle)?.as_str();
    if !ENTITIES.contains(&key) {
        return None;
    }
    let values = &snapshot.get(handle).ok()?.values;
    let mut rows = Rows::default();
    rows.text("general", "kind", label(localize, key));
    general(&mut rows, snapshot, values, choices);
    for (name, text) in measures(snapshot, id) {
        rows.text("geometry", name, text);
    }
    let registry = snapshot.registry();
    let reader = Reader::new(registry, key, values);
    if let Some(Value::Point2(p)) = reader.get("position") {
        rows.text("geometry", "position", format!("{:.4}, {:.4}", p.x, p.y));
    }
    let declared = &registry.get(key)?.schema.fields;
    for name in DETAILS {
        let Some(field) = declared.iter().find(|f| f.name == *name) else {
            continue;
        };
        let value = reader.get(name);
        match (&field.value_type, value) {
            (ValueType::Reference(_), Some(Value::Reference(id))) => {
                rows.text(
                    "details",
                    name,
                    name_of(snapshot, Some(*id)).unwrap_or_default(),
                );
            }
            (ValueType::F64, value) => {
                let shown = match value {
                    Some(Value::F64(v)) if ANGLES.contains(name) => Some(Value::F64(degrees(*v))),
                    value => value.cloned(),
                };
                rows.add("details", name, ValueType::F64, shown);
            }
            // What a leader holds is an enum named as the text of a text; it is not a value to edit.
            (ValueType::Enum(_), _) if *name == "content" => {}
            (ValueType::String | ValueType::Bool | ValueType::Enum(_), value) => {
                rows.add("details", name, field.value_type.clone(), value.cloned());
            }
            _ => {}
        }
    }
    Some(rows)
}

/// Degrees without the noise a conversion from radians leaves in the last digits.
fn degrees(radians: f64) -> f64 {
    (radians.to_degrees() * 1e9).round() / 1e9
}

/// The model of `selection`: the rows its entities share.
fn model(
    snapshot: &Snapshot,
    selection: &[ObjectId],
    choices: &Choices,
    localize: &dyn Localize,
) -> arc_base::Result<PropertyModel> {
    let entities: Vec<(ObjectId, Rows)> = selection
        .iter()
        .take(MAX_SHOWN)
        .filter_map(|id| Some((*id, rows(snapshot, *id, choices, localize)?)))
        .collect();
    let objects: Vec<PropertyObject<'_>> = entities
        .iter()
        .map(|(id, rows)| PropertyObject {
            id: *id,
            fields: &rows.fields,
            values: &rows.values,
            read_only: &rows.read_only,
            overridden: &[],
        })
        .collect();
    PropertyModel::build(&objects)
}

/// The command of an edit the grid made: `intent` names the entities, the field and the value the
/// grid shows. `None` when the edit changes nothing the panel can name.
fn command(intent: &Intent, choices: &Choices) -> Option<Intent> {
    let objects = intent.params.get("objects")?.clone();
    let field = intent.params.get("field")?.as_str()?;
    let value = intent.params.get("value")?;
    let own = |values: &[String]| -> Option<Json> {
        let code = usize::try_from(value.as_u64()?).ok()?;
        match code {
            0 => Some(json!("by_layer")),
            1 => Some(json!("by_block")),
            _ => values.get(code - 2).map(|name| json!(name)),
        }
    };
    let position = || usize::try_from(value.as_u64()?).ok();
    let change = |value: Json| {
        Intent::new(CHANGE)
            .with("objects", objects.clone())
            .with(field, value)
    };
    Some(match field {
        "layer" => change(json!(choices.layers.get(position()?)?)),
        "color" => change(match position()? {
            0 => json!("by_layer"),
            1 => json!("by_block"),
            at if at < COLORS.len() + 2 => json!(at - 1),
            _ => return None,
        }),
        "linetype" => change(own(&choices.linetypes)?),
        "lineweight" => change(match position()? {
            0 => json!("by_layer"),
            1 => json!("by_block"),
            at => json!(WEIGHTS.get(at - 2).filter(|w| **w <= MAX_LINEWEIGHT_MM)?),
        }),
        "linetype_scale" | "transparency" => change(value.clone()),
        _ => {
            let value = match value.as_f64() {
                Some(v) if ANGLES.contains(&field) => json!(v * PI / 180.0),
                // Without a text of its own a dimension shows what it measures.
                _ if field == "text_override" && value.as_str() == Some("") => Json::Null,
                _ => value.clone(),
            };
            Intent::new(MODIFY)
                .with("objects", objects)
                .with("field", field)
                .with("value", value)
        }
    })
}

/// What the panel read, until the drawing, the selection or the language changes.
struct Held {
    document: String,
    revision: u64,
    selection: Vec<ObjectId>,
    language: String,
    choices: Choices,
    model: PropertyModel,
}

/// The property panel of the drawing.
#[derive(Default)]
pub struct Properties {
    grid: PropertyGrid,
    held: Option<Held>,
}

impl Panel for Properties {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        let (Some(view), Some(id)) = (cx.view.as_deref_mut(), cx.tab) else {
            return;
        };
        let Ok(tab) = cx.app.tab(id) else {
            return;
        };
        let snapshot = tab.document().snapshot();
        let document = format!("{id:?}");
        let current = self.held.take().filter(|h| {
            h.document == document
                && h.revision == snapshot.revision()
                && h.selection == view.selection()
                && h.language == cx.language
        });
        let held = match current {
            Some(held) => held,
            None => {
                let choices = Choices::of(&snapshot);
                match model(&snapshot, view.selection(), &choices, cx.localize) {
                    Ok(model) => Held {
                        document,
                        revision: snapshot.revision(),
                        selection: view.selection().to_vec(),
                        language: cx.language.to_owned(),
                        choices,
                        model,
                    },
                    Err(error) => {
                        cx.actions.push(Action::Error(error));
                        return;
                    }
                }
            }
        };
        if held.model.objects.is_empty() {
            ui.weak(
                cx.localize
                    .message(NONE.message_id, &[])
                    .unwrap_or_default(),
            );
        } else {
            let units = DisplayUnits::default();
            let label = |name: &str| label(cx.localize, name);
            let context = GridContext {
                localize: cx.localize,
                label: &label,
                units: &units,
                decimal_separator: arc_ui::decimal_separator(cx.language),
                edit_command: MODIFY,
            };
            let edit = ScrollArea::vertical()
                .id_salt("draftbuilder-properties")
                .show(ui, |ui| self.grid.show(ui, &held.model, &context))
                .inner;
            if let Some(intent) = edit.and_then(|edit| command(&edit, &held.choices)) {
                cx.actions.push(Action::Intent(intent));
            }
        }
        self.held = Some(held);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, reason = "tests")]
mod tests {
    use std::sync::Arc;

    use arc_command::{Invocation, Invoker, Permission, Session, Surface};
    use arc_doc::graph::Evaluators;
    use arc_doc::{Document, DocumentConfig};
    use arc_ui::Shown;

    use super::*;

    /// Messages that show their own identifier.
    struct Ids;

    impl Localize for Ids {
        fn message(&self, id: &str, _: &[(&str, arc_base::error::Value)]) -> Option<String> {
            Some(id.to_owned())
        }
    }

    fn run(document: &Document, command: &str, params: Json) -> Json {
        let commands = draftbuilder_commands::registry().unwrap();
        let session = Session::new(
            Surface::Automation,
            [Permission::Edit, Permission::Read, Permission::FileRead],
        );
        let invocation = Invocation::new(command, params);
        let ran = Invoker::new(&commands).invoke(document, &session, invocation);
        ran.unwrap().value
    }

    fn shown(model: &PropertyModel, name: &str) -> Option<Shown> {
        let mut rows = model.categories.iter().flat_map(|c| &c.rows);
        rows.find(|r| r.name == name).map(|r| r.shown.clone())
    }

    #[test]
    fn every_name_the_panel_shows_has_a_message() {
        let types = draftbuilder_commands::types().unwrap();
        let has = |name: &str| LABELS.iter().any(|(key, _)| *key == name);
        for key in ENTITIES {
            assert!(has(key), "{key}");
            for field in &types.get(key).unwrap().schema.fields {
                if !DETAILS.contains(&field.name.as_str()) {
                    continue;
                }
                assert!(has(&field.name), "{}", field.name);
                if let ValueType::Enum(variants) = &field.value_type
                    && field.name != "content"
                {
                    for variant in variants {
                        assert!(has(&variant.name), "{}", variant.name);
                    }
                }
            }
        }
        for name in COLORS {
            assert!(has(name), "{name}");
        }
    }

    #[test]
    fn an_edit_in_the_panel_changes_the_entities_it_shows() {
        let empty = Snapshot::empty(Arc::new(draftbuilder_commands::types().unwrap()));
        let config = DocumentConfig::default();
        let document = Document::open(empty, Arc::new(Evaluators::new()), config).unwrap();
        draftbuilder_commands::install(&document);
        run(
            &document,
            "draftbuilder.drawing.new",
            json!({"unit": "millimeter"}),
        );
        run(
            &document,
            "core.draft.layer.create",
            json!({"name": "Walls"}),
        );
        run(
            &document,
            "draftbuilder.draw.line",
            json!({"points": [[0.0, 0.0], [30.0, 40.0]]}),
        );
        run(
            &document,
            "draftbuilder.text.line",
            json!({"position": [1.0, 2.0], "lines": ["Room"], "height": 2.5}),
        );
        let find = |key: &str| {
            let snapshot = document.snapshot();
            let mut objects = snapshot.iter_type(key).unwrap();
            objects.next().unwrap().1.id
        };
        let (line, text) = (find("core.draft.line"), find("core.draft.text"));
        let read = |ids: &[ObjectId]| {
            let snapshot = document.snapshot();
            let choices = Choices::of(&snapshot);
            (model(&snapshot, ids, &choices, &Ids).unwrap(), choices)
        };
        let edit = |ids: &[ObjectId], field: &str, value: Json| {
            let (_, choices) = read(ids);
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            let edit = Intent::new(MODIFY)
                .with("objects", json!(ids))
                .with("field", field)
                .with("value", value);
            let intent = command(&edit, &choices).unwrap();
            run(&document, &intent.command, Json::Object(intent.params));
        };
        let (both, choices) = read(&[line, text]);
        assert_eq!(shown(&both, "kind"), Some(Shown::Mixed));
        assert_eq!(shown(&both, "length"), None);
        let walls = choices.layers.iter().position(|n| n == "Walls").unwrap();
        edit(&[line, text], "layer", json!(walls));
        edit(&[line, text], "color", json!(2));
        edit(&[line, text], "lineweight", json!(9));
        edit(&[text], "height", json!(5.0));
        edit(&[text], "rotation", json!(90.0));
        edit(&[text], "halign", json!(1));

        let (both, _) = read(&[line, text]);
        let number = |code: usize| Some(Shown::Value(Value::Enum(u32::try_from(code).unwrap())));
        assert_eq!(shown(&both, "layer"), number(walls));
        assert_eq!(shown(&both, "color"), number(2));
        assert_eq!(shown(&both, "lineweight"), number(9));
        let (one, _) = read(&[text]);
        assert_eq!(shown(&one, "height"), Some(Shown::Value(Value::F64(5.0))));
        assert_eq!(
            shown(&one, "rotation"),
            Some(Shown::Value(Value::F64(90.0)))
        );
        assert_eq!(shown(&one, "halign"), number(1));
        let (one, _) = read(&[line]);
        let Some(Shown::Value(Value::String(length))) = shown(&one, "length") else {
            panic!("a line has a length")
        };
        assert!(length.starts_with("50"), "{length}");
    }
}
