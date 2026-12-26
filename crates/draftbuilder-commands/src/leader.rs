//! Multi-leaders: MLEADER (`draftbuilder.leader.create`) points from a text or a block to places of the
//! drawing, MLEADEREDIT (`draftbuilder.leader.edit`) adds and removes lines, and MLEADERSTYLE
//! (`draftbuilder.leader.style`) creates and changes the styles that hold the sizes. The entity and its
//! drawing are the foundation's (`arc-draft`).

use arc_base::math::{Point2, Vector2};
use arc_base::{Error, ObjectId, Result};
use arc_command::{
    Accept, Context, IdParam, KeywordOption, Prompt, PromptInput, PromptState, Registry, Step,
};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::leader::{MAX_POINTS, MULTILEADER, multi};
use arc_draft::style::LEADER_STYLE;
use arc_draft::types;
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::block::block_named;
use crate::draw::create::{
    Created, Creator, done, from_meters, keyword_of, machine, meters_per_unit, option, point_of,
};
use crate::draw::geometry::coincident;
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::transform::Changed;
use crate::modify::{entity_key, keyword_answer, point, point_answer, refuse_locked};
use crate::text::style::{STANDARD, check_name, named_or_new};
use crate::text::{MAX_LINES, NEXT_LINE, check_finite, invalid, style_named, style_of, text};
use crate::vocabulary::{Area, register_names};

/// The session key of the name of the leader style used last, which the prompts use.
const CURRENT_STYLE: &str = "draftbuilder.remembered.leader_style";
/// The most lines of a multi-leader that a command makes.
const MAX_LEADERS: usize = 100;

/// Parameters of `draftbuilder.leader.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeaderParams {
    /// The lines, each from its arrow tip through its corners, in drawing units.
    #[schemars(length(min = 1, max = 100))]
    pub leaders: Vec<Vec<[f64; 2]>>,
    /// The point where the lines meet the landing, in drawing units. The content is on the side of it
    /// that the arrows are not.
    pub landing: [f64; 2],
    /// The text, one line each. Not with `block`.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub lines: Vec<String>,
    /// The name of a block to show in place of a text.
    #[serde(default)]
    pub block: Option<String>,
    /// The scale of the block, above zero; 1 when absent.
    #[serde(default)]
    pub block_scale: Option<f64>,
    /// The name of a leader style; absent, the style `Standard` when the drawing has it.
    #[serde(default)]
    pub style: Option<String>,
}

/// Parameters of `draftbuilder.leader.edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeaderEditParams {
    /// The multi-leader.
    pub object: IdParam,
    /// Lines to add, each from its arrow tip through its corners, in drawing units.
    #[serde(default)]
    #[schemars(length(max = 100))]
    pub add: Vec<Vec<[f64; 2]>>,
    /// Points in drawing units; for each, the line whose arrow is nearest to it is removed. The last
    /// line stays.
    #[serde(default)]
    #[schemars(length(max = 100))]
    pub remove: Vec<[f64; 2]>,
}

/// The arrowhead of a leader style.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Arrowhead {
    /// A filled triangle.
    ClosedFilled,
    /// The outline of a triangle.
    Closed,
    /// Two strokes.
    Open,
    /// A filled circle.
    Dot,
    /// A slanted stroke.
    Tick,
    /// None.
    None,
}

/// Parameters of `draftbuilder.leader.style`. A value left out keeps the style's, or takes the default
/// in a new style. Sizes are in drawing units.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeaderStyleParams {
    /// The name, compared without regard to case.
    #[schemars(length(min = 1, max = 255))]
    pub name: String,
    /// The name of the text style.
    #[serde(default)]
    pub text_style: Option<String>,
    /// The height of the text, above zero.
    #[serde(default)]
    pub text_height: Option<f64>,
    /// The arrowhead.
    #[serde(default)]
    pub arrow: Option<Arrowhead>,
    /// The size of the arrowhead.
    #[serde(default)]
    pub arrow_size: Option<f64>,
    /// The length of the landing; 0 leaves it out.
    #[serde(default)]
    pub landing: Option<f64>,
    /// The gap between the landing and the content.
    #[serde(default)]
    pub gap: Option<f64>,
}

/// The result of a command that creates or changes a style.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StyleResult {
    /// The style.
    pub id: IdParam,
    /// Whether the command created it.
    pub created: bool,
}

const CREATE_LABEL: Message = Message {
    message_id: "db-cmd-leader-create-label",
};
const CREATE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-leader-create-description",
};
const EDIT_LABEL: Message = Message {
    message_id: "db-cmd-leader-edit-label",
};
const EDIT_DESCRIPTION: Message = Message {
    message_id: "db-cmd-leader-edit-description",
};
const STYLE_LABEL: Message = Message {
    message_id: "db-cmd-leader-style-label",
};
const STYLE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-leader-style-description",
};
const ARROW: Message = Message {
    message_id: "db-cmd-leader-arrow",
};
const LANDING: Message = Message {
    message_id: "db-cmd-leader-landing",
};
const LINE: Message = Message {
    message_id: "db-cmd-leader-line",
};
const BLOCK: Message = Message {
    message_id: "db-cmd-leader-block",
};
const STYLE: Message = Message {
    message_id: "db-cmd-leader-style-name",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-leader-object",
};
const ACTION: Message = Message {
    message_id: "db-cmd-leader-action",
};
const NEW_ARROW: Message = Message {
    message_id: "db-cmd-leader-new-arrow",
};
const OLD_ARROW: Message = Message {
    message_id: "db-cmd-leader-old-arrow",
};
const TEXT_HEIGHT: Message = Message {
    message_id: "db-cmd-leader-style-text-height",
};
const ARROW_SIZE: Message = Message {
    message_id: "db-cmd-leader-style-arrow-size",
};
const LANDING_LENGTH: Message = Message {
    message_id: "db-cmd-leader-style-landing",
};
const OPTION_BLOCK: Message = Message {
    message_id: "db-cmd-leader-option-block",
};
const OPTION_STYLE: Message = Message {
    message_id: "db-cmd-leader-option-style",
};
const OPTION_ADD: Message = Message {
    message_id: "db-cmd-leader-option-add",
};
const OPTION_REMOVE: Message = Message {
    message_id: "db-cmd-leader-option-remove",
};

/// The style of the type `key` that `name` names, or `Standard` without a name.
pub(crate) fn used_style(
    snapshot: &Snapshot,
    key: &str,
    name: Option<&str>,
) -> Result<Option<ObjectId>> {
    let Some(name) = name else {
        return Ok(style_named(snapshot, key, STANDARD));
    };
    let id = style_named(snapshot, key, name);
    id.map(Some)
        .ok_or_else(|| Error::new(codes::STYLE_UNKNOWN).with_detail("name", name))
}

/// The stored values of `style`, or those of a new style of the type `key`.
pub(crate) fn style_values(
    snapshot: &Snapshot,
    key: &str,
    style: Option<ObjectId>,
) -> Vec<Option<Value>> {
    style
        .and_then(|id| snapshot.get(snapshot.resolve(id).ok()?).ok())
        .map_or_else(
            || types::defaults(snapshot.registry(), key),
            |object| object.values.clone(),
        )
}

/// The style name that the prompts use: the one of the setting `key`, when this drawing has it.
pub(crate) fn remembered(state: &PromptState<'_>, setting: &str, key: &str) -> Option<String> {
    let name = state.setting(setting)?.as_str()?.to_owned();
    style_named(state.snapshot, key, &name).map(|_| name)
}

/// The points of one line, checked.
fn line_points(field: &str, line: &[[f64; 2]]) -> Result<Vec<Point2>> {
    if line.is_empty() || u64::try_from(line.len()).is_ok_and(|n| n > MAX_POINTS) {
        return Err(invalid(field));
    }
    for p in line {
        check_finite(field, p)?;
    }
    Ok(line.iter().map(|p| Point2::new(p[0], p[1])).collect())
}

/// `leaders` as the stored lines of a multi-leader.
pub(crate) fn leaders_value(leaders: &[Vec<Point2>]) -> Value {
    let line = |l: &Vec<Point2>| Value::List(l.iter().map(|p| Value::Point2(*p)).collect());
    Value::List(leaders.iter().map(line).collect())
}

/// The stored lines of a multi-leader.
pub(crate) fn leaders_of(values: &[Option<Value>]) -> Vec<Vec<Point2>> {
    let Some(Some(Value::List(lines))) = values.get(multi::LEADERS) else {
        return Vec::new();
    };
    let points = |line: &Value| match line {
        Value::List(points) => points
            .iter()
            .filter_map(|p| match p {
                Value::Point2(p) => Some(*p),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    lines.iter().map(points).collect()
}

fn create(ctx: &mut Context<'_>, p: LeaderParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    if p.leaders.is_empty() || p.leaders.len() > MAX_LEADERS {
        return Err(invalid("leaders"));
    }
    let leaders = p.leaders.iter().map(|l| line_points("leaders", l));
    let leaders = leaders.collect::<Result<Vec<_>>>()?;
    check_finite("landing", &p.landing)?;
    let landing = Point2::new(p.landing[0], p.landing[1]);
    let ends = || leaders.iter().filter_map(|l| l.last());
    if ends().any(|end| coincident(*end, landing)) {
        return Err(invalid("landing"));
    }
    let style = used_style(&snapshot, LEADER_STYLE, p.style.as_deref())?;
    let mut fields = match &p.block {
        Some(name) => {
            if !p.lines.is_empty() {
                return Err(Error::new(codes::PARAMS_CONFLICT));
            }
            let scale = p.block_scale.unwrap_or(1.0);
            if !scale.is_finite() || scale <= 0.0 {
                return Err(invalid("block_scale"));
            }
            vec![
                (multi::CONTENT, Value::Enum(1)),
                (
                    multi::BLOCK,
                    Value::Reference(block_named(&snapshot, name)?),
                ),
                (multi::BLOCK_SCALE, Value::F64(scale)),
            ]
        }
        None => {
            let text = text_of(&p.lines)?;
            vec![
                (multi::CONTENT, Value::Enum(0)),
                (multi::TEXT, Value::String(text)),
            ]
        }
    };
    let mut creator = Creator::new(&snapshot)?;
    // The entity stores the end of the landing, where the content is.
    let values = style_values(&snapshot, LEADER_STYLE, style);
    let sizes = Reader::new(snapshot.registry(), LEADER_STYLE, &values);
    let length = if sizes.bool_or("landing", true) {
        sizes.f64_or("landing_length", 0.0) / creator.annotation.unwrap_or(1.0)
    } else {
        0.0
    };
    let left = ends().map(|end| end.x - landing.x).sum::<f64>() > 0.0;
    let along = Vector2::new(if left { -length } else { length }, 0.0);
    fields.extend([
        (multi::LEADERS, leaders_value(&leaders)),
        (multi::POSITION, Value::Point2(landing + along)),
        (multi::DIRECTION, Value::Enum(u32::from(left))),
        (multi::ATTACHMENT, Value::Enum(1)),
    ]);
    fields.extend(style.map(|id| (multi::STYLE, Value::Reference(id))));
    creator.add(ctx, MULTILEADER, fields)?;
    if let Some(name) = p.style {
        // A full settings store never fails the command.
        let _ = ctx.set_setting(CURRENT_STYLE, serde_json::json!(name));
    }
    Ok(creator.finish(ctx))
}

/// The text of a multi-leader from its lines, checked.
pub(crate) fn text_of(lines: &[String]) -> Result<String> {
    let text = lines.join("\n");
    if lines.len() > MAX_LINES
        || text.trim().is_empty()
        || lines.iter().any(|l| l.chars().any(char::is_control))
        || text.len() as u64 > types::TEXT_BYTES
    {
        return Err(invalid("lines"));
    }
    Ok(text)
}

fn edit(ctx: &mut Context<'_>, p: LeaderEditParams) -> Result<Changed> {
    let id = p.object.0;
    let snapshot = ctx.snapshot().clone();
    if entity_key(&snapshot, id)? != MULTILEADER {
        return Err(Error::new(arc_draft::error::codes::OBJECT_WRONG_TYPE)
            .with_detail("id", id.to_string()));
    }
    refuse_locked(&snapshot, &[id])?;
    if p.add.is_empty() && p.remove.is_empty() {
        return Err(Error::new(codes::NOTHING_TO_CHANGE));
    }
    let mut leaders = leaders_of(&snapshot.get(snapshot.resolve(id)?)?.values);
    for at in &p.remove {
        check_finite("remove", at)?;
        let at = Point2::new(at[0], at[1]);
        let distance = |line: &[Point2]| line.first().map_or(f64::MAX, |tip| (tip - at).norm());
        let nearest = (0..leaders.len())
            .min_by(|a, b| distance(&leaders[*a]).total_cmp(&distance(&leaders[*b])));
        match nearest {
            Some(index) if leaders.len() + p.add.len() > 1 => {
                leaders.remove(index);
            }
            _ => return Err(invalid("remove")),
        }
    }
    for line in &p.add {
        leaders.push(line_points("add", line)?);
    }
    if leaders.len() > MAX_LEADERS {
        return Err(invalid("add"));
    }
    ctx.txn()?
        .modify(id, FieldPath::new("leaders"), Some(leaders_value(&leaders)))?;
    ctx.set_selection(vec![id])?;
    Ok(Changed {
        objects: vec![p.object],
    })
}

fn style(ctx: &mut Context<'_>, p: LeaderStyleParams) -> Result<StyleResult> {
    check_name(&p.name)?;
    let sizes = [
        ("text_height", p.text_height, true),
        ("arrow_size", p.arrow_size, false),
        ("landing_length", p.landing, false),
        ("text_gap", p.gap, false),
    ];
    for (field, value, positive) in sizes {
        if value.is_some_and(|v| !v.is_finite() || v < 0.0 || (positive && v == 0.0)) {
            return Err(invalid(field));
        }
    }
    let text_style = style_of(ctx.snapshot(), p.text_style.as_deref())?;
    let (id, created) = named_or_new(ctx, LEADER_STYLE, MULTILEADER, &p.name)?;
    let sizes = sizes
        .into_iter()
        .filter_map(|(name, value, _)| Some((name, Value::F64(value?))));
    let others = [
        ("text_style", text_style.map(Value::Reference)),
        ("arrow", p.arrow.map(|a| Value::Enum(a as u32))),
        ("landing", p.landing.map(|l| Value::Bool(l > 0.0))),
    ];
    let others = others
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)));
    let txn = ctx.txn()?;
    for (name, value) in sizes.chain(others) {
        txn.modify(id, FieldPath::new(name), Some(value))?;
    }
    // A full settings store never fails the command.
    let _ = ctx.set_setting(CURRENT_STYLE, serde_json::json!(p.name));
    Ok(StyleResult {
        id: IdParam(id),
        created,
    })
}

fn create_next(state: &PromptState<'_>) -> Result<Step> {
    let (mut points, mut lines) = (Vec::new(), Vec::new());
    let (mut pending, mut ended) = (None, false);
    let (mut block, mut named) = (None, remembered(state, CURRENT_STYLE, LEADER_STYLE));
    for answer in state.answers {
        pending = None;
        match (answer.key.as_str(), &answer.input) {
            ("block", PromptInput::Text(name)) => block = Some(name.clone()),
            ("style", PromptInput::Text(name)) => named = Some(name.clone()),
            ("line", PromptInput::Text(line)) if line.is_empty() => ended = true,
            ("line", PromptInput::Text(line)) => lines.push(line.clone()),
            (_, input) => {
                pending = keyword_of(input).map(str::to_owned);
                points.extend(point_of(state, input));
            }
        }
    }
    let ask = |key: &str, message: Message, accept: Accept| {
        Ok(Step::Ask(Prompt::new(key, message.message_id, accept)))
    };
    match pending.as_deref() {
        Some("block") => return ask("block", BLOCK, text(1)),
        Some("style") => return ask("style", STYLE, text(1)),
        _ => {}
    }
    let options = || {
        let words: [KeywordOption; 2] = [
            option("block", OPTION_BLOCK, Some('b')),
            option("style", OPTION_STYLE, Some('s')),
        ];
        Accept::keywords(words)
    };
    let [arrow, landing, ..] = points.as_slice() else {
        let (key, message) = match points.as_slice() {
            [] => ("arrow", ARROW),
            _ => ("landing", LANDING),
        };
        let prompt = Prompt::new(key, message.message_id, point());
        return Ok(Step::Ask(prompt.or(options())));
    };
    if block.is_none() && !ended {
        if lines.is_empty() {
            return ask("line", LINE, text(1));
        }
        let next = Prompt::new("line", NEXT_LINE.message_id, text(0));
        return Ok(Step::Ask(
            next.with_default(PromptInput::Text(String::new())),
        ));
    }
    done(serde_json::json!({
        "leaders": [[[arrow.x, arrow.y]]], "landing": [landing.x, landing.y],
        "lines": lines, "block": block, "style": named
    }))
}

fn create_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "style" => {
            used_style(state.snapshot, LEADER_STYLE, Some(name)).map(|_| ())
        }
        PromptInput::Text(name) if prompt.key == "block" => {
            block_named(state.snapshot, name).map(|_| ())
        }
        _ => Ok(()),
    }
}

fn edit_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Pick(object)) = state.answer("object") else {
        let types = vec![MULTILEADER.to_owned()];
        return Ok(Step::Ask(Prompt::new(
            "object",
            OBJECT.message_id,
            Accept::Pick { types },
        )));
    };
    let Some(action) = keyword_answer(state, "action") else {
        let words = [
            option("add", OPTION_ADD, Some('a')),
            option("remove", OPTION_REMOVE, Some('r')),
        ];
        return Ok(Step::Ask(
            Prompt::new("action", ACTION.message_id, Accept::keywords(words))
                .with_default(PromptInput::Keyword("add".to_owned())),
        ));
    };
    let add = action == "add";
    let Some(at) = point_answer(state, "at") else {
        let message = if add { NEW_ARROW } else { OLD_ARROW };
        return Ok(Step::Ask(Prompt::new("at", message.message_id, point())));
    };
    done(if add {
        serde_json::json!({"object": object.to_string(), "add": [[at]]})
    } else {
        serde_json::json!({"object": object.to_string(), "remove": [at]})
    })
}

fn style_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        let mut prompt = Prompt::new("name", STYLE.message_id, text(1));
        if let Some(current) = remembered(state, CURRENT_STYLE, LEADER_STYLE) {
            prompt = prompt.with_default(PromptInput::Text(current));
        }
        return Ok(Step::Ask(prompt));
    };
    let snapshot = state.snapshot;
    // The defaults of the prompts are the values of the style, or of a new one.
    let values = style_values(
        snapshot,
        LEADER_STYLE,
        style_named(snapshot, LEADER_STYLE, name),
    );
    let stored = Reader::new(snapshot.registry(), LEADER_STYLE, &values);
    let mut params = serde_json::json!({"name": name});
    for (key, field, message) in [
        ("text_height", "text_height", TEXT_HEIGHT),
        ("arrow_size", "arrow_size", ARROW_SIZE),
        ("landing", "landing_length", LANDING_LENGTH),
    ] {
        let Some(PromptInput::Distance(meters)) = state.answer(key) else {
            let shown = key != "landing" || stored.bool_or("landing", true);
            let size = if shown {
                stored.f64_or(field, 0.0)
            } else {
                0.0
            };
            return Ok(Step::Ask(
                Prompt::new(key, message.message_id, Accept::distance())
                    .with_default(PromptInput::Distance(size * meters_per_unit(snapshot))),
            ));
        };
        params[key] = serde_json::json!(from_meters(snapshot, *meters));
    }
    done(params)
}

fn style_check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "name" => check_name(name),
        PromptInput::Distance(d) if *d < 0.0 || (*d == 0.0 && prompt.key == "text_height") => {
            Err(invalid(&prompt.key))
        }
        _ => Ok(()),
    }
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let accept: crate::draw::create::CheckFn = crate::draw::create::accept_all;
    for command in [
        spec(
            "draftbuilder.leader.create",
            CREATE_LABEL,
            CREATE_DESCRIPTION,
            create,
        )
        .with_prompt(machine(create_next, create_check)),
        spec(
            "draftbuilder.leader.edit",
            EDIT_LABEL,
            EDIT_DESCRIPTION,
            edit,
        )
        .with_prompt(machine(edit_next, accept)),
        spec(
            "draftbuilder.leader.style",
            STYLE_LABEL,
            STYLE_DESCRIPTION,
            style,
        )
        .with_prompt(machine(style_next, style_check)),
    ] {
        registry.register(command)?;
    }
    register_names(registry, Area::Leader)
}
