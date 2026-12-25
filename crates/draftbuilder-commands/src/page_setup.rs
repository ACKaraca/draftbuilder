//! PAGESETUP (`draftbuilder.layout.page_setup`), area `plot`: the paper, the margins, the plotted area and
//! the scale a layout is plotted with.
//!
//! The settings are fields of the foundation's layout (`arc-draft`), so a save to DXF keeps them.

use arc_base::{Dimension, Error, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{FieldPath, Value};
use arc_draft::layout::{LAYOUT, sheet_size};
use arc_draft::types::SpaceUnit;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{done, keyword_of, machine, option, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::layout::{current, held, name_prompt, named, remember, unit_of};
use crate::plot::{OPTION_WINDOW, ORIENTATIONS, Orientation, PAPERS, Paper, corner_prompt, window};
use crate::plot_style::stored_name;
use crate::text::{invalid, text};

/// Parameters of `draftbuilder.layout.page_setup`. A setting that is absent stays as it is; the paper
/// and the margins do not move what is drawn on the sheet.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageSetupParams {
    /// The name of the layout.
    #[schemars(length(min = 1, max = 255))]
    pub layout: String,
    /// The paper size.
    #[serde(default)]
    pub paper: Option<Paper>,
    /// The orientation.
    #[serde(default)]
    pub orientation: Option<Orientation>,
    /// The blank margin at every edge of the paper, in millimeters.
    #[serde(default)]
    pub margin: Option<f64>,
    /// The part of the sheet that is plotted.
    #[serde(default)]
    pub area: Option<PageArea>,
    /// The sheet length one paper length stands for, both in one unit: 1 plots the sheet at its size, 2
    /// at half of it.
    #[serde(default)]
    pub scale: Option<f64>,
    /// The name of the plot style table of the drawing that sets the pens; an empty name for none.
    #[serde(default)]
    #[schemars(length(max = 255))]
    pub style_table: Option<String>,
}

/// The part of a sheet that is plotted.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PageArea {
    /// The sheet inside its margins.
    Layout {},
    /// Everything drawn on the sheet.
    Extents {},
    /// The part between two opposite corners.
    Window {
        /// The corners, in the unit of the layout from the lower left corner of the paper.
        corners: [[f64; 2]; 2],
    },
}

/// The result of `draftbuilder.layout.page_setup`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageSetupResult {
    /// The space of the layout.
    pub space: IdParam,
}

const LABEL: Message = Message {
    message_id: "db-cmd-page-setup-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-page-setup-description",
};
const PAPER: Message = Message {
    message_id: "db-cmd-page-setup-paper",
};
const ORIENTATION: Message = Message {
    message_id: "db-cmd-page-setup-orientation",
};
const MARGIN: Message = Message {
    message_id: "db-cmd-page-setup-margin",
};
const AREA: Message = Message {
    message_id: "db-cmd-page-setup-area",
};
const SCALE: Message = Message {
    message_id: "db-cmd-page-setup-scale",
};
pub(crate) const STYLE_TABLE: Message = Message {
    message_id: "db-cmd-page-setup-style-table",
};
pub(crate) const OPTION_NONE: Message = Message {
    message_id: "db-cmd-page-setup-option-none",
};
const OPTION_KEEP: Message = Message {
    message_id: "db-cmd-page-setup-option-keep",
};
const OPTION_LAYOUT: Message = Message {
    message_id: "db-cmd-page-setup-option-layout",
};
const OPTION_EXTENTS: Message = Message {
    message_id: "db-cmd-page-setup-option-extents",
};

fn run(ctx: &mut Context<'_>, p: PageSetupParams) -> Result<PageSetupResult> {
    let snapshot = ctx.snapshot().clone();
    let space = named(&snapshot, &p.layout)?;
    let sheet = *held(&snapshot, &[LAYOUT], space)
        .first()
        .ok_or_else(|| Error::new(codes::LAYOUT_UNKNOWN).with_detail("name", p.layout.as_str()))?;
    let (width, height) = sheet_size(&snapshot.get(snapshot.resolve(sheet)?)?.values);
    // The settings are in the unit of the layout, which in a drawing of another origin may be the inch.
    let millimeter = SpaceUnit::Millimeter.factor_to(unit_of(&snapshot, space)?);
    let mut changes: Vec<(&str, Value)> = Vec::new();
    if p.paper.is_some() || p.orientation.is_some() {
        let across = p
            .orientation
            .map_or(width > height, |o| o == Orientation::Landscape);
        // Named upright and turned for landscape, whichever way the paper was named before.
        let (short, long) = match p.paper {
            Some(paper) => {
                changes.push(("paper_name", Value::String(paper.name().to_owned())));
                let (short, long) = paper.sides();
                (short * millimeter, long * millimeter)
            }
            None => (width.min(height), width.max(height)),
        };
        let turned = if across {
            arc_draft::layout::Orientation::Landscape
        } else {
            arc_draft::layout::Orientation::Portrait
        };
        changes.extend([
            ("paper_width", Value::F64(short)),
            ("paper_height", Value::F64(long)),
            ("orientation", Value::Enum(turned as u32)),
        ]);
    }
    if let Some(margin) = p.margin {
        if !(margin.is_finite() && margin >= 0.0) {
            return Err(invalid("margin"));
        }
        let sides = ["margin_left", "margin_bottom", "margin_right", "margin_top"];
        changes.extend(sides.map(|side| (side, Value::F64(margin * millimeter))));
    }
    match p.area {
        Some(PageArea::Layout {}) => changes.push(("plot_area", Value::Enum(0))),
        Some(PageArea::Extents {}) => changes.push(("plot_area", Value::Enum(1))),
        Some(PageArea::Window { corners }) => {
            let [min, max] = window("area", corners)?;
            changes.extend([
                ("plot_area", Value::Enum(2)),
                ("window_min", Value::Point2(min)),
                ("window_max", Value::Point2(max)),
            ]);
        }
        None => {}
    }
    if let Some(scale) = p.scale {
        let ratio = scale.recip();
        if !(ratio.is_finite() && ratio > 0.0) {
            return Err(invalid("scale"));
        }
        changes.push(("plot_scale", Value::F64(ratio)));
    }
    if let Some(name) = &p.style_table {
        let name = if name.is_empty() {
            String::new()
        } else {
            stored_name(&snapshot, name)?
        };
        changes.push(("plot_style_table", Value::String(name)));
    }
    if changes.is_empty() {
        return Err(Error::new(codes::NOTHING_TO_CHANGE));
    }
    let txn = ctx.txn()?;
    for (field, value) in changes {
        txn.modify(sheet, FieldPath::new(field), Some(value))?;
    }
    remember(ctx, &p.layout);
    Ok(PageSetupResult {
        space: IdParam(space),
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(layout)) = state.answer("layout") else {
        return Ok(Step::Ask(name_prompt(state)));
    };
    let keep = || option("keep", OPTION_KEEP, Some('k'));
    let kept = || PromptInput::Keyword("keep".to_owned());
    let word = |key| state.answer(key).and_then(keyword_of);
    let corner = |key| state.answer(key).and_then(|input| point_of(state, input));
    for (key, message, choices) in [
        ("paper", PAPER, &PAPERS[..]),
        ("orientation", ORIENTATION, &ORIENTATIONS[..]),
    ] {
        if state.answer(key).is_none() {
            let words = choices.iter().map(|(id, label)| option(id, *label, None));
            let accept = Accept::keywords(words.chain([keep()]));
            let prompt = Prompt::new(key, message.message_id, accept);
            return Ok(Step::Ask(prompt.with_default(kept())));
        }
    }
    let number = |key: &str, message: Message| {
        Step::Ask(
            Prompt::new(key, message.message_id, Accept::number(Dimension::NONE))
                .or(Accept::keywords([keep()]))
                .with_default(kept()),
        )
    };
    if state.answer("margin").is_none() {
        return Ok(number("margin", MARGIN));
    }
    let area = match word("area") {
        None => {
            let mut words = vec![
                option("layout", OPTION_LAYOUT, Some('l')),
                option("extents", OPTION_EXTENTS, Some('e')),
            ];
            // The pointer gives corners of the current space only.
            if current(state.snapshot) == named(state.snapshot, layout).ok() {
                words.push(option("window", OPTION_WINDOW, Some('w')));
            }
            words.push(keep());
            let prompt = Prompt::new("area", AREA.message_id, Accept::keywords(words));
            return Ok(Step::Ask(prompt.with_default(kept())));
        }
        Some("keep") => None,
        Some("window") => match (corner("corner"), corner("other_corner")) {
            (None, _) => return Ok(corner_prompt(false)),
            (_, None) => return Ok(corner_prompt(true)),
            (Some(a), Some(b)) => {
                Some(serde_json::json!({"kind": "window", "corners": [[a.x, a.y], [b.x, b.y]]}))
            }
        },
        Some(kind) => Some(serde_json::json!({"kind": kind})),
    };
    if state.answer("scale").is_none() {
        return Ok(number("scale", SCALE));
    }
    let table = match state.answer("style_table") {
        Some(PromptInput::Text(name)) => Some(name.as_str()),
        Some(input) if keyword_of(input) == Some("none") => Some(""),
        None if crate::plot_style::count(state.snapshot) > 0 => {
            let words = [
                option("none", OPTION_NONE, None),
                option("keep", OPTION_KEEP, None),
            ];
            return Ok(Step::Ask(
                Prompt::new("style_table", STYLE_TABLE.message_id, text(1))
                    .or(Accept::keywords(words))
                    .with_default(kept()),
            ));
        }
        _ => None,
    };
    let chosen = |key| word(key).filter(|word| *word != "keep");
    let typed = |key| match state.answer(key) {
        Some(PromptInput::Number(n)) => Some(n.value()),
        _ => None,
    };
    done(serde_json::json!({
        "layout": layout, "paper": chosen("paper"), "orientation": chosen("orientation"),
        "margin": typed("margin"), "area": area, "scale": typed("scale"),
        "style_table": table
    }))
}

fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("margin", PromptInput::Number(n)) if n.value() < 0.0 => Err(invalid("margin")),
        _ => crate::plot::check(state, prompt, input),
    }
}

/// The command of the module.
pub(crate) fn command() -> CommandSpec {
    spec("draftbuilder.layout.page_setup", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, check))
}
