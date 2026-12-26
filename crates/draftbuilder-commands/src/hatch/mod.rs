//! Hatch commands (area `hatch`): HATCH ([`create`]) fills the areas around points or inside objects,
//! HATCHEDIT ([`edit`]) changes hatches and HATCHLOAD ([`load`]) takes the patterns of a pattern file
//! into the drawing, each as a product command `draftbuilder.hatch.<name>`.
//!
//! The entity, its patterns and its drawing are the foundation's (`arc-draft`). An associative hatch
//! refers only to the entities that bound it, so it follows them and no other entity. The rows of the
//! capability document, with what each command supports, are in `docs/architecture/overview.md`.

mod create;
mod edit;
mod load;

pub use load::LOAD_PATTERNS;

use std::sync::Arc;

use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, Context, Prompt, PromptInput, PromptState, Registry};
use arc_doc::{FieldPath, Header, Snapshot, Value};
use arc_draft::hatch::{HATCH, HATCH_PATTERN, loops_of_region, object_value, resolve};
use arc_draft::hatch_pattern::{HatchPattern, PatternLine, library};
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::draw::create::{keyword_of, option};
use crate::draw::spec;
use crate::error::Message;
use crate::text::{invalid, style_named, text};
use crate::tolerance::drafting;
use crate::vocabulary::{Area, register_names};

/// The session key of the name of the pattern last used.
const PATTERN: &str = "draftbuilder.remembered.hatch_pattern";
/// The pattern before one is used.
const DEFAULT_PATTERN: &str = "diagonal-lines";
/// The name that stands for a solid fill where a pattern name is typed.
const SOLID: &str = "solid";

const PATTERN_NAME: Message = Message {
    message_id: "db-cmd-hatch-pattern",
};
const SCALE: Message = Message {
    message_id: "db-cmd-hatch-scale",
};
const ANGLE: Message = Message {
    message_id: "db-cmd-hatch-angle",
};
const SPACING: Message = Message {
    message_id: "db-cmd-hatch-spacing",
};
const CROSSED: Message = Message {
    message_id: "db-cmd-hatch-crossed",
};
const ISLAND: Message = Message {
    message_id: "db-cmd-hatch-island",
};
const OPTION_PATTERN: Message = Message {
    message_id: "db-cmd-hatch-option-pattern",
};
const OPTION_LINES: Message = Message {
    message_id: "db-cmd-hatch-option-lines",
};
const OPTION_SCALE: Message = Message {
    message_id: "db-cmd-hatch-option-scale",
};
const OPTION_ANGLE: Message = Message {
    message_id: "db-cmd-hatch-option-angle",
};
const OPTION_ISLAND: Message = Message {
    message_id: "db-cmd-hatch-option-island",
};
const OPTION_ALTERNATING: Message = Message {
    message_id: "db-cmd-hatch-option-alternating",
};
const OPTION_OUTERMOST: Message = Message {
    message_id: "db-cmd-hatch-option-outermost",
};
const OPTION_IGNORE: Message = Message {
    message_id: "db-cmd-hatch-option-ignore",
};
const OPTION_YES: Message = Message {
    message_id: "db-cmd-modify-option-yes",
};
const OPTION_NO: Message = Message {
    message_id: "db-cmd-modify-option-no",
};

/// What fills a hatch.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fill {
    /// A solid fill in the color of the hatch.
    Solid,
    /// A pattern of the drawing or of the built-in library.
    Named {
        /// The name, compared without regard to case.
        #[schemars(length(min = 1, max = 255))]
        name: String,
    },
    /// Parallel lines, horizontal before the angle of the hatch.
    Lines {
        /// The distance of the lines, in drawing units before the scale, above zero.
        spacing: f64,
        /// Whether a second set of lines crosses the first at a right angle.
        #[serde(default)]
        crossed: bool,
    },
}

/// What the areas nested inside a hatched area become.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Island {
    /// Every second nesting level is filled.
    #[default]
    Alternating,
    /// Only the outermost area is filled.
    Outermost,
    /// Nested areas are filled over.
    Ignore,
}

impl Island {
    fn mode(self) -> arc_geom::trace::IslandMode {
        arc_draft::hatch::island_of(self as u32)
    }
}

/// The fields of the fill: its kind, the pattern it refers to and its own lines. A pattern of the
/// library that the drawing does not have yet is added to the drawing.
fn fill_fields(ctx: &mut Context<'_>, fill: &Fill) -> Result<[(&'static str, Option<Value>); 3]> {
    let (kind, pattern, lines) = match fill {
        Fill::Solid => (1, None, Vec::new()),
        Fill::Named { name } => (0, Some(Value::Reference(pattern(ctx, name)?)), Vec::new()),
        Fill::Lines { spacing, crossed } => {
            let mut lines = Vec::new();
            for angle in [0.0, 90.0].into_iter().take(1 + usize::from(*crossed)) {
                let line = PatternLine {
                    angle,
                    origin: arc_base::math::Point2::origin(),
                    shift: 0.0,
                    spacing: *spacing,
                    dashes: Vec::new(),
                };
                if *spacing <= 0.0 {
                    return Err(invalid("spacing"));
                }
                line.validate()?;
                lines.push(line.to_value());
            }
            (0, None, lines)
        }
    };
    Ok([
        ("kind", Some(Value::Enum(kind))),
        ("pattern", pattern),
        ("inline", Some(Value::List(lines))),
    ])
}

/// The built-in pattern of the name.
fn built_in(name: &str) -> Option<HatchPattern> {
    let library: Arc<_> = library().ok()?;
    library.get(&name.to_lowercase()).cloned()
}

/// The pattern of the drawing with the name, added from the library when the drawing has none.
fn pattern(ctx: &mut Context<'_>, name: &str) -> Result<ObjectId> {
    if let Some(id) = style_named(ctx.txn()?.snapshot(), HATCH_PATTERN, name) {
        return Ok(id);
    }
    let pattern = built_in(name).ok_or_else(|| pattern_unknown(name))?;
    add_pattern(ctx, &pattern)
}

fn pattern_unknown(name: &str) -> Error {
    Error::new(arc_draft::error::codes::PATTERN_UNKNOWN).with_arg("name", name)
}

fn add_pattern(ctx: &mut Context<'_>, pattern: &HatchPattern) -> Result<ObjectId> {
    let id: ObjectId = ctx.new_id();
    let values = vec![
        Some(Value::String(pattern.name.clone())),
        pattern.description.clone().map(Value::String),
        Some(Value::List(Vec::<Value>::from(pattern))),
    ];
    ctx.txn()?
        .create(HATCH_PATTERN, id, Header::default(), values)?;
    Ok(id)
}

/// Refuses a scale that is not above zero and an angle that is not finite.
fn check_numbers(scale: Option<f64>, angle: Option<f64>) -> Result<()> {
    if scale.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
        return Err(invalid("scale"));
    }
    if angle.is_some_and(|a| !a.is_finite()) {
        return Err(invalid("angle"));
    }
    Ok(())
}

/// The entities the hatch `id` follows; empty for a hatch that follows none, also when one of its
/// entities is gone.
pub(crate) fn boundary_objects(snapshot: &Snapshot, id: ObjectId) -> Result<Vec<ObjectId>> {
    let object = snapshot.get(snapshot.resolve(id)?)?;
    let reader = Reader::new(snapshot.registry(), HATCH, &object.values);
    let Some(Value::List(items)) = reader.get("boundary_objects") else {
        return Ok(Vec::new());
    };
    let objects: Option<Vec<ObjectId>> = items
        .iter()
        .map(|item| match item {
            Value::Record(fields) => match fields.first() {
                Some(Some(Value::Reference(id))) => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .collect();
    Ok(objects.unwrap_or_default())
}

/// Stores in the hatch `target` the boundary of the hatch `source`, with `entity_for` giving the entity
/// that takes the place of each boundary entity. When one has none the hatch keeps the shape it has
/// now and follows nothing.
///
/// # Errors
///
/// The errors of the object lookup and of the transaction.
pub(crate) fn refer_boundary(
    ctx: &mut Context<'_>,
    source: ObjectId,
    target: ObjectId,
    entity_for: impl Fn(ObjectId) -> Option<ObjectId>,
) -> Result<()> {
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot();
    let old = boundary_objects(snapshot, source)?;
    let new: Option<Vec<ObjectId>> = old.iter().map(|id| entity_for(*id)).collect();
    let Some(new) = new else {
        // A boundary that encloses nothing now leaves the stored shape.
        let loops = resolve(
            snapshot,
            source,
            &arc_draft::display::DisplayOptions::default(),
        )
        .and_then(|now| loops_of_region(&now.region, &drafting()))
        .ok();
        if let Some(loops) = loops {
            txn.modify(target, FieldPath::new("loops"), Some(Value::List(loops)))?;
        }
        let none = Value::List(Vec::new());
        txn.modify(target, FieldPath::new("boundary_objects"), Some(none))?;
        txn.modify(target, FieldPath::new("pick"), None)?;
        return Ok(());
    };
    if new != old {
        let objects = Value::List(new.into_iter().map(object_value).collect());
        txn.modify(target, FieldPath::new("boundary_objects"), Some(objects))?;
    }
    Ok(())
}

/// The options of a hatch told at the prompts so far, as parameters.
#[derive(Default)]
struct Told {
    fill: Option<serde_json::Value>,
    scale: Option<f64>,
    angle: Option<f64>,
    island: Option<String>,
}

impl Told {
    fn new(state: &PromptState<'_>) -> Self {
        let mut told = Self::default();
        let mut spacing = 0.0;
        for answer in state.answers {
            match (answer.key.as_str(), &answer.input) {
                ("pattern", PromptInput::Text(name)) => told.fill = Some(named(name)),
                ("scale", PromptInput::Number(q)) => told.scale = Some(q.value()),
                ("angle", PromptInput::Angle(radians)) => told.angle = Some(*radians),
                ("spacing", PromptInput::Distance(d)) => {
                    spacing = crate::draw::create::from_meters(state.snapshot, *d);
                }
                ("crossed", input) => {
                    let crossed = keyword_of(input) == Some("yes");
                    told.fill = Some(
                        serde_json::json!({"mode": "lines", "spacing": spacing, "crossed": crossed}),
                    );
                }
                ("island", input) => told.island = keyword_of(input).map(str::to_owned),
                _ => {}
            }
        }
        told
    }
}

/// The fill a typed pattern name stands for.
fn named(name: &str) -> serde_json::Value {
    if name.eq_ignore_ascii_case(SOLID) {
        serde_json::json!({"mode": "solid"})
    } else {
        serde_json::json!({"mode": "named", "name": name})
    }
}

/// The options every hatch prompt offers.
fn options() -> Vec<arc_command::KeywordOption> {
    vec![
        option("pattern", OPTION_PATTERN, Some('p')),
        option("lines", OPTION_LINES, Some('l')),
        option("scale", OPTION_SCALE, Some('s')),
        option("angle", OPTION_ANGLE, Some('a')),
        option("island", OPTION_ISLAND, Some('i')),
    ]
}

/// The prompt that asks the value of the option the last answer chose, `None` when none waits.
fn option_prompt(state: &PromptState<'_>) -> Option<Prompt> {
    let last = state.answers.last()?;
    if last.key == "spacing" {
        let accept = Accept::keywords([
            option("yes", OPTION_YES, Some('y')),
            option("no", OPTION_NO, Some('n')),
        ]);
        return Some(
            Prompt::new("crossed", CROSSED.message_id, accept)
                .with_default(PromptInput::Keyword("no".to_owned())),
        );
    }
    Some(match keyword_of(&last.input)? {
        "pattern" => Prompt::new("pattern", PATTERN_NAME.message_id, text(1))
            .with_default(PromptInput::Text(current_pattern(state))),
        "lines" => Prompt::new("spacing", SPACING.message_id, Accept::distance()),
        "scale" => Prompt::new(
            "scale",
            SCALE.message_id,
            Accept::Number {
                dimension: arc_base::Dimension::NONE,
                min: Some(0.0),
                max: None,
                integer: false,
            },
        ),
        "angle" => Prompt::new(
            "angle",
            ANGLE.message_id,
            Accept::Angle {
                min: None,
                max: None,
            },
        ),
        "island" => Prompt::new(
            "island",
            ISLAND.message_id,
            Accept::keywords([
                option("alternating", OPTION_ALTERNATING, Some('a')),
                option("outermost", OPTION_OUTERMOST, Some('o')),
                option("ignore", OPTION_IGNORE, Some('i')),
            ]),
        ),
        _ => return None,
    })
}

/// The pattern used last, when this drawing or the library has it.
fn current_pattern(state: &PromptState<'_>) -> String {
    state
        .setting(PATTERN)
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|name| known(state.snapshot, name))
        .unwrap_or_else(|| DEFAULT_PATTERN.to_owned())
}

fn known(snapshot: &Snapshot, name: &str) -> bool {
    name.eq_ignore_ascii_case(SOLID)
        || style_named(snapshot, HATCH_PATTERN, name).is_some()
        || built_in(name).is_some()
}

/// Refuses an option value that the command would refuse.
fn check_option(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("pattern", PromptInput::Text(name)) if !known(state.snapshot, name) => {
            Err(pattern_unknown(name))
        }
        ("scale", PromptInput::Number(q)) => check_numbers(Some(q.value()), None),
        ("spacing", PromptInput::Distance(d)) if *d <= 0.0 => Err(invalid("spacing")),
        _ => Ok(()),
    }
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let specs = create::specs()
        .into_iter()
        .chain(edit::specs())
        .chain(load::specs());
    for command in specs {
        registry.register(command)?;
    }
    register_names(registry, Area::Hatch)
}
