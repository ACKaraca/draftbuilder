//! MTEXT (`draftbuilder.text.paragraph`, typed `MTEXT`): paragraph text wrapped to a width, one
//! rich text entity with a paragraph per line.

use arc_base::Result;
use arc_base::math::Point2;
use arc_command::{
    Accept, CommandSpec, Context, PointDims, Prompt, PromptInput, PromptState, Step,
};
use arc_doc::Value;
use arc_draft::commands::AttachmentParam;
use arc_draft::text::{RICH_TEXT, field, paragraphs_from_plain, paragraphs_value};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    BOX, OPTION_HEIGHT, OPTION_JUSTIFY, OPTION_STYLE, Told, check, check_finite, creator,
    height_prompt, invalid, keywords, style_value,
};
use crate::draw::create::{Created, done, from_meters, machine, option};
use crate::error::Message;
use crate::settings::remember::{TEXT_HEIGHT, remembering};

/// Parameters of `draftbuilder.text.paragraph`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextParagraphParams {
    /// The paragraphs, as plain text.
    #[schemars(length(min = 1, max = 1000))]
    pub lines: Vec<String>,
    /// The attachment point, in drawing units.
    pub position: [f64; 2],
    /// The width at which lines wrap, in drawing units; 0 does not wrap.
    #[serde(default)]
    pub width: f64,
    /// Which point of the text `position` is.
    #[serde(default)]
    pub attachment: AttachmentParam,
    /// The height, in drawing units and on paper for an annotative text, above zero; absent takes the style's height, else 2.5. Refused
    /// when the style has a fixed height.
    #[serde(default)]
    pub height: Option<f64>,
    /// The rotation in radians.
    #[serde(default)]
    pub rotation: f64,
    /// The name of a text style.
    #[serde(default)]
    pub style: Option<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-text-paragraph-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-text-paragraph-description",
};
const FIRST: Message = Message {
    message_id: "db-cmd-text-paragraph-first",
};
const OPPOSITE: Message = Message {
    message_id: "db-cmd-text-paragraph-opposite",
};

fn run(ctx: &mut Context<'_>, p: TextParagraphParams) -> Result<Created> {
    check_finite("position", &p.position)?;
    check_finite("rotation", &[p.rotation])?;
    if !p.width.is_finite() || p.width < 0.0 {
        return Err(invalid("width"));
    }
    let (mut creator, style) = creator(ctx.snapshot(), &p.lines, p.height, p.style.as_deref())?;
    let paragraphs = paragraphs_from_plain(&p.lines.join("\n"), ctx.limits())?;
    let mut fields = vec![
        (field::CONTENT, paragraphs_value(&paragraphs)),
        (
            field::POSITION,
            Value::Point2(Point2::new(p.position[0], p.position[1])),
        ),
        (field::ROTATION, Value::F64(p.rotation)),
        (field::HEIGHT, Value::F64(p.height.unwrap_or(0.0))),
        // The width is one in the drawing; an annotative text stores the one on paper.
        (
            field::WIDTH,
            Value::F64(p.width * creator.annotation.unwrap_or(1.0)),
        ),
        (field::ATTACHMENT, Value::Enum(p.attachment as u32)),
    ];
    fields.extend(style_value(field::STYLE, style));
    creator.add(ctx, RICH_TEXT, fields)?;
    Ok(creator.finish(ctx))
}

/// The attachment point `justify` of the box between two corners.
fn attachment_point(a: Point2, b: Point2, justify: &str) -> [f64; 2] {
    let x = match justify {
        j if j.ends_with("left") => a.x.min(b.x),
        j if j.ends_with("right") => a.x.max(b.x),
        _ => a.x.midpoint(b.x),
    };
    let y = match justify {
        j if j.starts_with("top") => a.y.max(b.y),
        j if j.starts_with("bottom") => a.y.min(b.y),
        _ => a.y.midpoint(b.y),
    };
    [x, y]
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let told = Told::new(state);
    if let Some(prompt) = told.option_prompt(state, Accept::keywords(keywords(&BOX))) {
        return Ok(Step::Ask(prompt));
    }
    let point = Accept::Point {
        dims: PointDims::Two,
    };
    let [first, opposite, ..] = told.points.as_slice() else {
        if told.points.is_empty() {
            let prompt = Prompt::new("first", FIRST.message_id, point);
            return Ok(Step::Ask(prompt));
        }
        let mut options = vec![
            option("justify", OPTION_JUSTIFY, Some('j')),
            option("style", OPTION_STYLE, Some('s')),
        ];
        if told.fixed_height(state).is_none() {
            options.push(option("height", OPTION_HEIGHT, Some('h')));
        }
        return Ok(Step::Ask(
            Prompt::new("opposite", OPPOSITE.message_id, point).or(Accept::keywords(options)),
        ));
    };
    if !told.ended {
        return Ok(Step::Ask(told.line_prompt()));
    }
    let justify = told.justify.as_deref().unwrap_or("top_left");
    // A style with a fixed height, chosen after the height, decides.
    // Without a height the last one applies, as the height prompt would offer it.
    let height = match told.fixed_height(state) {
        Some(_) => None,
        None => told.height.or_else(|| match height_prompt(state).default {
            Some(PromptInput::Distance(meters)) => Some(from_meters(state.snapshot, meters)),
            _ => None,
        }),
    };
    done(serde_json::json!({
        "lines": told.lines, "position": attachment_point(*first, *opposite, justify),
        "width": (first.x - opposite.x).abs(), "attachment": justify, "height": height,
        "style": told.style
    }))
}

pub(super) fn spec() -> CommandSpec {
    let run = remembering(run, |p: &TextParagraphParams, per_unit| {
        p.height
            .map(|h| (TEXT_HEIGHT, h * per_unit))
            .into_iter()
            .collect()
    });
    super::spec("draftbuilder.text.paragraph", LABEL, DESCRIPTION, run)
        .with_prompt(machine(next, check))
}
