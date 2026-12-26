//! TEXT (`draftbuilder.text.line`, typed `TEXT`): one single-line text entity per line, each line
//! below the one before it.

use arc_base::Result;
use arc_base::math::{Point2, Vector2};
use arc_command::{
    Accept, CommandSpec, Context, PointDims, Prompt, PromptInput, PromptState, Step,
};
use arc_doc::Value;
use arc_draft::commands::{HAlignParam, VAlignParam};
use arc_draft::text::{DEFAULT_HEIGHT, TEXT, field};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    BASELINE, BOX, OPTION_JUSTIFY, OPTION_STYLE, Told, check, check_finite, creator, fixed_height,
    height_prompt, keywords, style_value,
};
use crate::draw::create::{Created, done, machine, option};
use crate::error::Message;
use crate::settings::remember::{TEXT_HEIGHT, TEXT_ROTATION, offered, remembering};

/// The distance between the baselines of two lines, in text heights: five thirds, the single line
/// spacing of the drawing format.
pub(crate) const LINE_PITCH: f64 = 5.0 / 3.0;

/// Parameters of `draftbuilder.text.line`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextLineParams {
    /// The lines, one text entity each. An empty line leaves its place free.
    #[schemars(length(min = 1, max = 1000))]
    pub lines: Vec<String>,
    /// The position of the first line, in drawing units.
    pub position: [f64; 2],
    /// The height, in drawing units and on paper for an annotative text, above zero; absent takes the style's height, else 2.5. Refused
    /// when the style has a fixed height.
    #[serde(default)]
    pub height: Option<f64>,
    /// The rotation in radians.
    #[serde(default)]
    pub rotation: f64,
    /// The horizontal alignment at the position.
    #[serde(default)]
    pub halign: HAlignParam,
    /// The vertical alignment at the position.
    #[serde(default)]
    pub valign: VAlignParam,
    /// The name of a text style.
    #[serde(default)]
    pub style: Option<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-text-line-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-text-line-description",
};
const POSITION: Message = Message {
    message_id: "db-cmd-text-line-position",
};
const ROTATION: Message = Message {
    message_id: "db-cmd-text-line-rotation",
};

fn run(ctx: &mut Context<'_>, p: TextLineParams) -> Result<Created> {
    check_finite("position", &p.position)?;
    check_finite("rotation", &[p.rotation])?;
    let snapshot = ctx.snapshot().clone();
    let (mut creator, style) = creator(&snapshot, &p.lines, p.height, p.style.as_deref())?;
    let height = p
        .height
        .or_else(|| fixed_height(&snapshot, style))
        .unwrap_or(DEFAULT_HEIGHT);
    let down = Vector2::new(p.rotation.sin(), -p.rotation.cos())
        * (height * LINE_PITCH / creator.annotation.unwrap_or(1.0));
    let mut at = Point2::new(p.position[0], p.position[1]);
    for line in p.lines {
        if !line.is_empty() {
            let mut fields = vec![
                (field::CONTENT, Value::String(line)),
                (field::POSITION, Value::Point2(at)),
                (field::ROTATION, Value::F64(p.rotation)),
                (field::HEIGHT, Value::F64(p.height.unwrap_or(0.0))),
                (field::HALIGN, Value::Enum(p.halign as u32)),
                (field::VALIGN, Value::Enum(p.valign as u32)),
            ];
            fields.extend(style_value(field::STYLE, style));
            creator.add(ctx, TEXT, fields)?;
        }
        at += down;
    }
    Ok(creator.finish(ctx))
}

/// The alignments of a justification keyword.
fn alignments(justify: Option<&str>) -> (&str, &str) {
    match justify {
        None => ("left", "baseline"),
        Some(id) => match id.split_once('_') {
            Some((vertical, horizontal)) => (horizontal, vertical),
            None => (id, "baseline"),
        },
    }
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let told = Told::new(state);
    let mut justifications = keywords(&BASELINE);
    justifications.extend(keywords(&BOX));
    if let Some(prompt) = told.option_prompt(state, Accept::keywords(justifications)) {
        return Ok(Step::Ask(prompt));
    }
    let Some(position) = told.points.first() else {
        return Ok(Step::Ask(
            Prompt::new(
                "position",
                POSITION.message_id,
                Accept::Point {
                    dims: PointDims::Two,
                },
            )
            .or(Accept::keywords([
                option("justify", OPTION_JUSTIFY, Some('j')),
                option("style", OPTION_STYLE, Some('s')),
            ])),
        ));
    };
    if told.height.is_none() && told.fixed_height(state).is_none() {
        return Ok(Step::Ask(height_prompt(state)));
    }
    let Some(rotation) = told.rotation else {
        let prompt = Prompt::new(
            "rotation",
            ROTATION.message_id,
            Accept::Angle {
                min: None,
                max: None,
            },
        )
        .with_default(PromptInput::Angle(0.0));
        return Ok(Step::Ask(offered(state, TEXT_ROTATION, prompt)));
    };
    if !told.ended {
        return Ok(Step::Ask(told.line_prompt()));
    }
    let (halign, valign) = alignments(told.justify.as_deref());
    done(serde_json::json!({
        "lines": told.lines, "position": [position.x, position.y], "height": told.height,
        "rotation": rotation, "halign": halign, "valign": valign, "style": told.style
    }))
}

pub(super) fn spec() -> CommandSpec {
    let run = remembering(run, |p: &TextLineParams, per_unit| {
        let mut values = vec![(TEXT_ROTATION, p.rotation)];
        values.extend(p.height.map(|h| (TEXT_HEIGHT, h * per_unit)));
        values
    });
    super::spec("draftbuilder.text.line", LABEL, DESCRIPTION, run).with_prompt(machine(next, check))
}
