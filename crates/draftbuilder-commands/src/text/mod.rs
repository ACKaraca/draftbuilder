//! Text commands (area `text`): single-line text ([`line`], TEXT), paragraph text ([`paragraph`],
//! MTEXT), editing the characters of a text ([`edit`], TEXTEDIT), finding and replacing ([`find`],
//! FIND) and text styles ([`style`], STYLE), each as a product command `draftbuilder.text.<name>`.
//!
//! The entities and the styles are the foundation's (`arc-draft`). The text comes from the
//! parameters or, line by line, from the command line; an empty line ends it. The rows of the
//! capability document, with what each command supports, are in `docs/architecture/overview.md`.

mod edit;
mod find;
pub(crate) mod line;
mod paragraph;
pub(crate) mod style;

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, KeywordOption, Prompt, PromptInput, PromptState, Registry};
use arc_doc::{Snapshot, Value};
use arc_draft::style::TEXT_STYLE;
use arc_draft::text::{DEFAULT_HEIGHT, style_field};
use arc_draft::types::f64_at;

use crate::draw::create::{Creator, meters_per_unit, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::fold::fold;
use crate::settings::remember::{TEXT_HEIGHT, offered};
use crate::vocabulary::{Area, register_names};

/// The most lines of one text command.
pub(crate) const MAX_LINES: usize = 1000;

const HEIGHT: Message = Message {
    message_id: "db-cmd-text-height",
};
const JUSTIFY: Message = Message {
    message_id: "db-cmd-text-justify",
};
const STYLE: Message = Message {
    message_id: "db-cmd-text-style-name",
};
const FIRST_LINE: Message = Message {
    message_id: "db-cmd-text-first-line",
};
pub(crate) const NEXT_LINE: Message = Message {
    message_id: "db-cmd-text-next-line",
};
const OPTION_HEIGHT: Message = Message {
    message_id: "db-cmd-text-option-height",
};
const OPTION_JUSTIFY: Message = Message {
    message_id: "db-cmd-text-option-justify",
};
const OPTION_STYLE: Message = Message {
    message_id: "db-cmd-text-option-style",
};

/// The justifications on the baseline, which only a single-line text has.
const BASELINE: [(&str, Message); 3] = [
    (
        "left",
        Message {
            message_id: "db-cmd-text-justify-left",
        },
    ),
    (
        "center",
        Message {
            message_id: "db-cmd-text-justify-center",
        },
    ),
    (
        "right",
        Message {
            message_id: "db-cmd-text-justify-right",
        },
    ),
];

/// The nine points of the text box, in the order of the foundation's attachment points: rows from
/// the top, each from the left.
const BOX: [(&str, Message); 9] = [
    (
        "top_left",
        Message {
            message_id: "db-cmd-text-justify-top-left",
        },
    ),
    (
        "top_center",
        Message {
            message_id: "db-cmd-text-justify-top-center",
        },
    ),
    (
        "top_right",
        Message {
            message_id: "db-cmd-text-justify-top-right",
        },
    ),
    (
        "middle_left",
        Message {
            message_id: "db-cmd-text-justify-middle-left",
        },
    ),
    (
        "middle_center",
        Message {
            message_id: "db-cmd-text-justify-middle-center",
        },
    ),
    (
        "middle_right",
        Message {
            message_id: "db-cmd-text-justify-middle-right",
        },
    ),
    (
        "bottom_left",
        Message {
            message_id: "db-cmd-text-justify-bottom-left",
        },
    ),
    (
        "bottom_center",
        Message {
            message_id: "db-cmd-text-justify-bottom-center",
        },
    ),
    (
        "bottom_right",
        Message {
            message_id: "db-cmd-text-justify-bottom-right",
        },
    ),
];

/// The style of the type `key` named `name`, compared without regard to case.
pub(crate) fn style_named(snapshot: &Snapshot, key: &str, name: &str) -> Option<ObjectId> {
    snapshot
        .iter_type(key)
        .ok()?
        .map(|(_, object)| object.id)
        .find(|id| {
            arc_draft_dxf::fields::name_of(snapshot, Some(*id))
                .is_some_and(|n| fold(&n) == fold(name))
        })
}

/// The style a text names, `None` when it names none.
pub(crate) fn style_of(snapshot: &Snapshot, name: Option<&str>) -> Result<Option<ObjectId>> {
    name.map(|name| {
        style_named(snapshot, TEXT_STYLE, name)
            .ok_or_else(|| Error::new(codes::TEXT_STYLE_UNKNOWN).with_detail("name", name))
    })
    .transpose()
}

/// The fixed height of a style, `None` when its height is variable.
pub(crate) fn fixed_height(snapshot: &Snapshot, style: Option<ObjectId>) -> Option<f64> {
    let object = snapshot.get(snapshot.resolve(style?).ok()?).ok()?;
    f64_at(&object.values, style_field::HEIGHT).filter(|h| *h > 0.0)
}

pub(crate) fn invalid(field: &str) -> Error {
    Error::new(codes::VALUE_INVALID).with_detail("field", field)
}

/// Refuses a height that is not positive, and a height beside a style that fixes it.
pub(crate) fn check_height(height: Option<f64>, fixed: Option<f64>) -> Result<()> {
    match height {
        Some(h) if !h.is_finite() || h <= 0.0 || fixed.is_some() => Err(invalid("height")),
        _ => Ok(()),
    }
}

pub(crate) fn check_finite(field: &str, values: &[f64]) -> Result<()> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(invalid(field))
    }
}

/// The optional reference field at `index`.
fn style_value(index: usize, style: Option<ObjectId>) -> Option<(usize, Value)> {
    style.map(|id| (index, Value::Reference(id)))
}

/// What the prompts of a text command have been told so far.
#[derive(Default)]
struct Told {
    points: Vec<Point2>,
    /// The option whose value is asked next.
    pending: Option<String>,
    justify: Option<String>,
    style: Option<String>,
    /// In drawing units.
    height: Option<f64>,
    rotation: Option<f64>,
    lines: Vec<String>,
    ended: bool,
}

impl Told {
    fn new(state: &PromptState<'_>) -> Self {
        let mut told = Self::default();
        for answer in state.answers {
            match (answer.key.as_str(), &answer.input) {
                ("justify", PromptInput::Keyword(k)) => told.justify = Some(k.clone()),
                ("style", PromptInput::Text(name)) => told.style = Some(name.clone()),
                ("height", PromptInput::Distance(meters)) => {
                    told.height = Some(meters / meters_per_unit(state.snapshot));
                }
                ("rotation", PromptInput::Angle(radians)) => told.rotation = Some(*radians),
                ("line", PromptInput::Text(text)) if text.is_empty() => told.ended = true,
                ("line", PromptInput::Text(text)) => told.lines.push(text.clone()),
                (_, PromptInput::Keyword(k)) => {
                    told.pending = Some(k.clone());
                    continue;
                }
                (_, input) => told.points.extend(point_of(state, input)),
            }
            told.pending = None;
        }
        told
    }

    /// The fixed height of the style told.
    fn fixed_height(&self, state: &PromptState<'_>) -> Option<f64> {
        fixed_height(
            state.snapshot,
            style_named(state.snapshot, TEXT_STYLE, self.style.as_deref()?),
        )
    }

    /// The prompt of the option that waits for its value.
    fn option_prompt(&self, state: &PromptState<'_>, justifications: Accept) -> Option<Prompt> {
        Some(match self.pending.as_deref()? {
            "justify" => Prompt::new("justify", JUSTIFY.message_id, justifications),
            "style" => Prompt::new("style", STYLE.message_id, text(1)),
            "height" => height_prompt(state),
            _ => return None,
        })
    }

    /// The prompt of the next line; an empty line ends the text once it has a line.
    fn line_prompt(&self) -> Prompt {
        if self.lines.is_empty() {
            Prompt::new("line", FIRST_LINE.message_id, text(1))
        } else {
            Prompt::new("line", NEXT_LINE.message_id, text(0))
                .with_default(PromptInput::Text(String::new()))
        }
    }
}

pub(crate) fn text(min_chars: usize) -> Accept {
    Accept::Text {
        min_chars,
        max_chars: None,
    }
}

fn height_prompt(state: &PromptState<'_>) -> Prompt {
    let default = DEFAULT_HEIGHT * meters_per_unit(state.snapshot);
    offered(
        state,
        TEXT_HEIGHT,
        Prompt::new("height", HEIGHT.message_id, Accept::distance())
            .with_default(PromptInput::Distance(default)),
    )
}

fn keywords(options: &[(&str, Message)]) -> Vec<KeywordOption> {
    options
        .iter()
        .map(|(id, label)| KeywordOption::new(*id, label.message_id))
        .collect()
}

/// Refuses the answers a text command would refuse: an unknown style, a height that is not
/// positive and a height beside a style that fixes it.
fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "style" => {
            style_of(state.snapshot, Some(name)).map(|_| ())
        }
        PromptInput::Distance(height) if prompt.key == "height" => {
            check_height(Some(*height), Told::new(state).fixed_height(state))
        }
        _ => Ok(()),
    }
}

/// A creator, after the checks every new text needs. Returns the style with it.
fn creator(
    snapshot: &Snapshot,
    lines: &[String],
    height: Option<f64>,
    style: Option<&str>,
) -> Result<(Creator, Option<ObjectId>)> {
    if lines.is_empty() || lines.len() > MAX_LINES {
        return Err(invalid("lines"));
    }
    let style = style_of(snapshot, style)?;
    check_height(height, fixed_height(snapshot, style))?;
    Ok((Creator::new(snapshot)?, style))
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    for command in [
        line::spec(),
        paragraph::spec(),
        edit::spec(),
        find::spec(),
        style::spec(),
    ] {
        registry.register(command)?;
    }
    register_names(registry, Area::Text)
}
