//! OBJECTSCALE (`draftbuilder.annotation.scale`), area `plot`: the annotation scales of texts and
//! dimensions, whose sizes are then paper sizes, and the annotation scale the model space shows.
//!
//! The scales and their display are the foundation's (`arc-draft`). A scale 1:N is given as N and stored as
//! its reciprocal, as the scale of a viewport is, because the foundation compares scales exactly. A DXF file
//! carries the scales as a record of its own (`draftbuilder-io`, `annotation`).

use arc_base::{Dimension, Error, ObjectId, Quantity, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Snapshot, SourceMap, Value};
use arc_draft::annotation::{Representation, representations};
use arc_draft::dimension::{self, DIMENSION};
use arc_draft::layout::{VIEWPORT, viewport};
use arc_draft::leader::{MULTILEADER, multi};
use arc_draft::text::{
    DEFAULT_HEIGHT, Paragraph, RICH_TEXT, TEXT, field, paragraphs_of, paragraphs_value,
};
use arc_draft::types::f64_at;
use draftbuilder_io::annotation::{EntryKind, Fields, Scales, anchor, exact, fields, rounded};
use draftbuilder_model::database::{FORMAT, SOURCE_DOCUMENT};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::draw::create::{done, machine, option};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::transform::Changed;
use crate::modify::{entity_key, keyword_answer, number_answer, refuse_locked, selection_answer};
use crate::settings::{self, store};
use crate::text::{fixed_height, invalid};

/// The setting that keeps the N of the current annotation scale 1:N.
pub const CURRENT: &str = "annotation.scale.current";
/// The setting that makes new texts and dimensions annotative.
pub const NEW_OBJECTS: &str = "annotation.new_objects";

/// Parameters of `draftbuilder.annotation.scale`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScaleParams {
    /// The texts, paragraph texts, dimensions and multi-leaders.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The scales to add, each as the N of 1:N. An object that is not annotative becomes annotative, at
    /// the current annotation scale too.
    #[serde(default)]
    #[schemars(length(max = 256))]
    pub add: Vec<f64>,
    /// The scales to remove, each as the N of 1:N. An annotative object keeps at least one.
    #[serde(default)]
    #[schemars(length(max = 256))]
    pub remove: Vec<f64>,
    /// Makes the objects annotative or not; a text keeps the size it has at the current annotation scale.
    #[serde(default)]
    pub annotative: Option<bool>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-annotation-scale-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-annotation-scale-description",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-annotation-scale-objects",
};
const ACTION: Message = Message {
    message_id: "db-cmd-annotation-scale-action",
};
const SCALE: Message = Message {
    message_id: "db-cmd-annotation-scale-scale",
};
const OPTION_ADD: Message = Message {
    message_id: "db-cmd-annotation-scale-option-add",
};
const OPTION_REMOVE: Message = Message {
    message_id: "db-cmd-annotation-scale-option-remove",
};
const OPTION_OFF: Message = Message {
    message_id: "db-cmd-annotation-scale-option-off",
};

/// The N of the current annotation scale 1:N of the drawing, when it stores one.
pub(crate) fn stored(snapshot: &Snapshot) -> Option<f64> {
    match store::row_value(snapshot, CURRENT) {
        Some(settings::Value::Real(n)) => Some(n),
        _ => None,
    }
}

/// The annotation scale `space` shows: the current one for the model space, 1:1 for a layout, whose
/// viewports have scales of their own.
#[must_use]
pub fn shown(snapshot: &Snapshot, space: Option<ObjectId>) -> f64 {
    if space.is_some() && space == crate::model_space(snapshot) {
        stored(snapshot).unwrap_or(1.0).recip()
    } else {
        1.0
    }
}

/// The scale of new texts and dimensions in the current space; `None` when they are not annotative.
pub(crate) fn of_new_objects(snapshot: &Snapshot) -> Option<f64> {
    let on = store::row_value(snapshot, NEW_OBJECTS) == Some(settings::Value::Bool(true));
    on.then(|| shown(snapshot, crate::current_space(snapshot)))
}

fn at(scale: f64) -> Representation {
    Representation {
        scale,
        position: None,
        text_position: None,
    }
}

fn scales_value(scales: &[Representation]) -> Value {
    Value::List(scales.iter().map(Representation::to_value).collect())
}

/// The annotation fields of a new object of `key` at `scale`.
pub(crate) fn new_fields(key: &str, scale: f64) -> Vec<(usize, Value)> {
    fields(key).map_or_else(Vec::new, |f| {
        vec![
            (f.annotative, Value::Bool(true)),
            (f.scales, scales_value(&[at(scale)])),
        ]
    })
}

/// The scales 1:N of `numbers`.
fn reciprocals(name: &str, numbers: &[f64]) -> Result<Vec<f64>> {
    let scale = |n: &f64| {
        let scale = n.recip();
        let usable = n.is_finite() && *n > 0.0 && scale.is_finite() && scale > 0.0;
        usable.then_some(scale).ok_or_else(|| invalid(name))
    };
    numbers.iter().map(scale).collect()
}

/// The sizes a text and the block of a multi-leader store, times `factor`; none for a dimension, whose sizes
/// are its style's.
fn sizes(
    snapshot: &Snapshot,
    key: &str,
    values: &[Option<Value>],
    factor: f64,
) -> Vec<(&'static str, Value)> {
    if key == DIMENSION {
        return Vec::new();
    }
    let sized = |v: f64| rounded(v * factor);
    if key == MULTILEADER {
        let scale = f64_at(values, multi::BLOCK_SCALE).unwrap_or(1.0);
        return vec![("block_scale", Value::F64(sized(scale)))];
    }
    let style = match values.get(field::STYLE) {
        Some(Some(Value::Reference(style))) => Some(*style),
        _ => None,
    };
    let own = f64_at(values, field::HEIGHT).filter(|h| *h > 0.0);
    let height = own.or_else(|| fixed_height(snapshot, style));
    let height = sized(height.unwrap_or(DEFAULT_HEIGHT));
    let mut out = vec![("height", Value::F64(height))];
    if key == TEXT {
        return out;
    }
    for (name, index) in [
        ("width", field::WIDTH),
        ("column_gutter", field::COLUMN_GUTTER),
        ("column_height", field::COLUMN_HEIGHT),
    ] {
        let size = f64_at(values, index).unwrap_or(0.0);
        out.push((name, Value::F64(sized(size))));
    }
    let mut paragraphs: Vec<Paragraph> = paragraphs_of(values);
    for p in &mut paragraphs {
        let lengths = [
            &mut p.indent_first,
            &mut p.indent,
            &mut p.space_before,
            &mut p.space_after,
        ];
        let heights = p.runs.iter_mut().filter_map(|r| r.height.as_mut());
        for length in lengths.into_iter().chain(&mut p.tabs).chain(heights) {
            *length = sized(*length);
        }
    }
    out.push(("paragraphs", paragraphs_value(&paragraphs)));
    out
}

/// The name of the position field of `key`.
fn position_name(key: &str) -> &'static str {
    if key == DIMENSION {
        "line_position"
    } else {
        "position"
    }
}

/// The changes of the object `values` of type `key`.
fn changes(
    snapshot: &Snapshot,
    key: &str,
    f: Fields,
    values: &[Option<Value>],
    (add, remove, annotative): (&[f64], &[f64], Option<bool>),
) -> Result<Vec<(&'static str, Value)>> {
    let was = matches!(values.get(f.annotative), Some(Some(Value::Bool(true))));
    let now = annotative.unwrap_or(was || !add.is_empty());
    let current = shown(snapshot, crate::current_space(snapshot));
    let mut scales = representations(values.get(f.scales).and_then(Option::as_ref));
    let mut out = Vec::new();
    if was && !now {
        // The object stays as the current scale, else its first one, shows it.
        #[expect(clippy::float_cmp, reason = "stored scales are compared exactly")]
        let kept = scales.iter().find(|r| r.scale == current);
        if let Some(r) = kept.or(scales.first()) {
            out.extend(sizes(snapshot, key, values, r.scale.recip()));
            out.extend(r.position.map(|p| (position_name(key), Value::Point2(p))));
            out.extend(r.text_position.map(|p| ("text_position", Value::Point2(p))));
        }
        scales.clear();
    } else {
        let first = (now && !was).then_some(current);
        if first.is_some() {
            out.extend(sizes(snapshot, key, values, current));
        }
        for scale in first.iter().chain(add) {
            #[expect(clippy::float_cmp, reason = "stored scales are compared exactly")]
            if !scales.iter().any(|r| r.scale == *scale) {
                scales.push(at(*scale));
            }
        }
        scales.retain(|r| !remove.contains(&r.scale));
        if now && scales.is_empty() {
            return Err(Error::new(codes::ANNOTATION_LAST_SCALE));
        }
    }
    out.push(("annotative", Value::Bool(now)));
    out.push(("scales", scales_value(&scales)));
    Ok(out)
}

fn run(ctx: &mut Context<'_>, p: ScaleParams) -> Result<Changed> {
    let add = reciprocals("add", &p.add)?;
    let remove = reciprocals("remove", &p.remove)?;
    if p.annotative == Some(false) && !add.is_empty() {
        return Err(invalid("add"));
    }
    if add.is_empty() && remove.is_empty() && p.annotative.is_none() {
        return Err(Error::new(codes::NOTHING_TO_CHANGE));
    }
    let snapshot = ctx.snapshot().clone();
    for IdParam(id) in &p.objects {
        let key = entity_key(&snapshot, *id)?;
        let fields = fields(&key).ok_or_else(|| {
            Error::new(arc_draft::error::codes::OBJECT_WRONG_TYPE).with_detail("id", id.to_string())
        })?;
        refuse_locked(&snapshot, &[*id])?;
        let values = &snapshot.get(snapshot.resolve(*id)?)?.values;
        let change = (add.as_slice(), remove.as_slice(), p.annotative);
        for (name, value) in changes(&snapshot, &key, fields, values, change)? {
            ctx.txn()?.modify(*id, FieldPath::new(name), Some(value))?;
        }
    }
    Ok(Changed { objects: p.objects })
}

/// Applies the scales of a file to the objects the import made, whose lengths it multiplied by `factor`,
/// and returns how many could not be applied.
pub(crate) fn load(ctx: &mut Context<'_>, scales: &Scales, factor: f64) -> Result<u64> {
    let snapshot = ctx.txn()?.snapshot().clone();
    // The scale of a viewport comes from two heights: it becomes the 1:N that the objects have.
    if let Ok(viewports) = snapshot.iter_type(VIEWPORT) {
        for (_, object) in viewports {
            let scale = f64_at(&object.values, viewport::ANNOTATION_SCALE).unwrap_or(1.0);
            let value = Some(Value::F64(exact(scale)));
            ctx.txn()?
                .modify(object.id, FieldPath::new("annotation_scale"), value)?;
        }
    }
    let mut unread = scales.unread;
    if let Some(n) = scales.current {
        let setting = settings::lookup(CURRENT)?;
        match settings::parse_json(setting, &serde_json::json!(n)) {
            Ok(value) => settings::write(ctx, setting, value)?,
            Err(_) => unread += 1,
        }
    }
    let map = SourceMap::of(&snapshot);
    for entry in &scales.entries {
        let id = map.resolve(FORMAT, SOURCE_DOCUMENT, &entry.handle.to_hex());
        let object = id.and_then(|id| {
            let at = snapshot.resolve(id).ok()?;
            let key = snapshot.type_key(at)?.as_str();
            Some((id, key, &snapshot.get(at).ok()?.values))
        });
        let found = object
            .and_then(|(id, key, values)| Some((id, loaded(key, values, &entry.kind, factor)?)));
        let Some((id, changes)) = found else {
            unread += 1;
            continue;
        };
        for (name, value) in changes {
            ctx.txn()?.modify(id, FieldPath::new(name), Some(value))?;
        }
    }
    Ok(unread)
}

/// The changes that give an imported object the scales `kind`; `None` when it is of another type.
fn loaded(
    key: &str,
    values: &[Option<Value>],
    kind: &EntryKind,
    factor: f64,
) -> Option<Vec<(&'static str, Value)>> {
    let (annotative, base, scales) = match kind {
        EntryKind::Viewport(scale) if key == VIEWPORT => {
            return Some(vec![("annotation_scale", Value::F64(*scale))]);
        }
        EntryKind::Viewport(_) => return None,
        EntryKind::Object {
            annotative,
            base,
            scales,
        } => (*annotative, *base, scales),
    };
    fields(key)?;
    let written = anchor(key, values);
    let placed = |p: arc_base::math::Point2| written + p.coords * factor;
    let scales: Vec<_> = scales
        .iter()
        .map(|r| Representation {
            scale: r.scale,
            position: r.position.map(placed),
            text_position: r.text_position.map(placed),
        })
        .collect();
    let mut out = vec![
        ("annotative", Value::Bool(annotative)),
        ("scales", scales_value(&scales)),
    ];
    if key != DIMENSION {
        out.push(("position", Value::Point2(written + base * factor)));
    }
    // The file has the size the first scale gives the text in the model.
    if let Some(first) = scales.first().filter(|_| annotative && key != DIMENSION) {
        let mut size = |name, index| {
            let model = f64_at(values, index).unwrap_or(0.0);
            out.push((name, Value::F64(rounded(model * first.scale))));
        };
        if key == MULTILEADER {
            size("block_scale", multi::BLOCK_SCALE);
        } else {
            size("height", field::HEIGHT);
        }
        if key == RICH_TEXT {
            size("width", field::WIDTH);
        }
    }
    Some(out)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(objects) = selection_answer(state, "objects") else {
        let types = [TEXT, RICH_TEXT, dimension::DIMENSION, MULTILEADER];
        let accept = Accept::Selection {
            min: 1,
            max: None,
            types: types.map(str::to_owned).to_vec(),
        };
        return Ok(Step::Ask(Prompt::new(
            "objects",
            OBJECTS.message_id,
            accept,
        )));
    };
    let Some(action) = keyword_answer(state, "action") else {
        let words = [
            option("add", OPTION_ADD, Some('a')),
            option("remove", OPTION_REMOVE, Some('r')),
            option("off", OPTION_OFF, Some('o')),
        ];
        return Ok(Step::Ask(
            Prompt::new("action", ACTION.message_id, Accept::keywords(words))
                .with_default(PromptInput::Keyword("add".to_owned())),
        ));
    };
    if action == "off" {
        return done(serde_json::json!({"objects": objects, "annotative": false}));
    }
    let Some(n) = number_answer(state, "scale") else {
        let accept = Accept::Number {
            dimension: Dimension::NONE,
            min: Some(f64::MIN_POSITIVE),
            max: None,
            integer: false,
        };
        let current = stored(state.snapshot).unwrap_or(1.0);
        return Ok(Step::Ask(
            Prompt::new("scale", SCALE.message_id, accept)
                .with_default(PromptInput::Number(Quantity::new(current, Dimension::NONE))),
        ));
    };
    done(serde_json::json!({"objects": objects, (action): [n]}))
}

pub(crate) fn command() -> CommandSpec {
    spec("draftbuilder.annotation.scale", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, |_, _, _| Ok(())))
}
