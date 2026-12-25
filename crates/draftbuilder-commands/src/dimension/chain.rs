//! DIMBASELINE (`draftbuilder.dimension.baseline`) and DIMCONTINUE
//! (`draftbuilder.dimension.continue`): linear dimensions that go on from a linear or an aligned
//! one, all from its first point with the dimension lines apart, or each from the end of the one
//! before on the same line.

use arc_base::math::{Point2, Vector2};
use arc_base::{ObjectId, Result};
use arc_command::{Accept, CommandSpec, Context, IdParam, Prompt, PromptInput, PromptState, Step};
use arc_doc::{Snapshot, Value};
use arc_draft::dimension::{
    ChainKind, DIMENSION, DefinitionPoint, Kind, points_of, resolve_definition_point, respace,
};
use arc_draft::style::DIM_STYLE;
use arc_draft::types::entity::DRAW_ORDER;
use arc_draft_dxf::fields::Reader;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{New, add, associate, id, pick, point, spec, two};
use crate::draw::create::{
    Created, Creator, OPTION_END, accept_all, done, machine, option, point_of,
};
use crate::error::Message;
use crate::text::invalid;

/// The spacing of baseline dimension lines, in text heights of the style.
const SPACING: f64 = 4.0;

/// Parameters of `draftbuilder.dimension.baseline`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionBaselineParams {
    /// The linear or aligned dimension to go on from.
    pub base: IdParam,
    /// The second point of each new dimension, in drawing units.
    #[schemars(length(min = 1, max = 1000))]
    pub points: Vec<[f64; 2]>,
    /// The distance between the dimension lines, in drawing units, above zero; absent takes four
    /// text heights of the style.
    #[serde(default)]
    pub spacing: Option<f64>,
}

/// Parameters of `draftbuilder.dimension.continue`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionContinueParams {
    /// The linear or aligned dimension to go on from.
    pub base: IdParam,
    /// The second point of each new dimension, in drawing units.
    #[schemars(length(min = 1, max = 1000))]
    pub points: Vec<[f64; 2]>,
}

const BASELINE_LABEL: Message = Message {
    message_id: "db-cmd-dimension-baseline-label",
};
const BASELINE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-baseline-description",
};
const CONTINUE_LABEL: Message = Message {
    message_id: "db-cmd-dimension-continue-label",
};
const CONTINUE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-continue-description",
};
const BASE: Message = Message {
    message_id: "db-cmd-dimension-base",
};
const NEXT: Message = Message {
    message_id: "db-cmd-dimension-next",
};

/// The dimension the new ones go on from, as it is drawn now.
struct Base {
    first: DefinitionPoint,
    second: DefinitionPoint,
    line: Point2,
    rotation: f64,
    style: Option<ObjectId>,
}

fn base_of(snapshot: &Snapshot, id: ObjectId) -> Result<Base> {
    let handle = snapshot.resolve(id)?;
    if snapshot.type_key(handle).map(|k| k.as_str()) != Some(DIMENSION) {
        return Err(invalid("base"));
    }
    let object = snapshot.get(handle)?;
    let r = Reader::new(snapshot.registry(), DIMENSION, &object.values);
    let kind = r.enum_code("kind").and_then(Kind::of);
    let mut points = points_of(&object.values);
    for p in &mut points {
        if let Some(now) = resolve_definition_point(snapshot, p)? {
            p.position = now;
        }
        // A lost reference is not handed on.
        if p.is_disassociated() {
            *p = DefinitionPoint::free(p.position);
        }
    }
    let (Some(Value::Point2(line)), Ok([first, second])) = (
        r.get("line_position"),
        <[DefinitionPoint; 2]>::try_from(points),
    ) else {
        return Err(invalid("base"));
    };
    let along = second.position - first.position;
    let rotation = match kind {
        Some(Kind::Linear) => r.f64_or("rotation", 0.0),
        Some(Kind::Aligned) => along.y.atan2(along.x),
        _ => return Err(invalid("base")),
    };
    Ok(Base {
        first,
        second,
        line: *line,
        rotation,
        style: r.reference("style"),
    })
}

/// Four text heights of the style as drawn, of the foundation's default style without one.
fn default_spacing(snapshot: &Snapshot, style: Option<ObjectId>) -> f64 {
    let text = style
        .and_then(|id| snapshot.resolve(id).ok())
        .and_then(|handle| snapshot.get(handle).ok())
        .map(|object| {
            let r = Reader::new(snapshot.registry(), DIM_STYLE, &object.values);
            r.f64_or("text_height", arc_draft::text::DEFAULT_HEIGHT)
                * r.f64_or("overall_scale", 1.0)
        })
        .filter(|height| *height > 0.0);
    SPACING * text.unwrap_or(arc_draft::text::DEFAULT_HEIGHT)
}

/// Creates the dimensions; `spacing` is `None` for a continued chain.
fn run(
    ctx: &mut Context<'_>,
    base: ObjectId,
    points: &[[f64; 2]],
    spacing: Option<f64>,
) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let base = base_of(&snapshot, base)?;
    let ends = points
        .iter()
        .map(|p| point("points", *p))
        .collect::<Result<Vec<_>>>()?;
    let ends = associate(&snapshot, &ends)?;
    let kind = if spacing.is_some() {
        ChainKind::Baseline
    } else {
        ChainKind::Continued
    };
    let normal = Vector2::new(-base.rotation.sin(), base.rotation.cos());
    let lines = respace(
        kind,
        spacing.unwrap_or(0.0),
        base.first.position,
        normal,
        base.line,
        ends.len() + 1,
    );
    let mut from = if spacing.is_some() {
        base.first
    } else {
        base.second
    };
    let mut creator = Creator::new(&snapshot)?;
    for (end, line) in ends.into_iter().zip(lines) {
        let new = New {
            kind: Kind::Linear,
            points: vec![from.clone(), end.clone()],
            line,
            rotation: base.rotation,
            text: None,
            style: base.style,
        };
        add(ctx, &mut creator, new)?;
        if spacing.is_none() {
            from = end;
        }
    }
    Ok(creator.finish(ctx))
}

fn baseline(ctx: &mut Context<'_>, p: DimensionBaselineParams) -> Result<Created> {
    let spacing = match p.spacing {
        Some(s) if s.is_finite() && s > 0.0 => s,
        Some(_) => return Err(invalid("spacing")),
        None => default_spacing(ctx.snapshot(), base_of(ctx.snapshot(), p.base.0)?.style),
    };
    run(ctx, p.base.0, &p.points, Some(spacing))
}

fn continued(ctx: &mut Context<'_>, p: DimensionContinueParams) -> Result<Created> {
    run(ctx, p.base.0, &p.points, None)
}

/// The linear or aligned dimension of the current space drawn last.
fn last_base(snapshot: &Snapshot) -> Option<ObjectId> {
    let space = crate::current_space(snapshot);
    snapshot
        .iter_type(DIMENSION)
        .ok()?
        .filter(|(_, o)| o.header.owner == space && base_of(snapshot, o.id).is_ok())
        .max_by_key(|(_, o)| match o.values.get(DRAW_ORDER) {
            Some(Some(Value::I64(order))) => *order,
            _ => 0,
        })
        .map(|(_, o)| o.id)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Pick(base)) = state.answer("base") else {
        let mut prompt = Prompt::new("base", BASE.message_id, pick(&[DIMENSION]));
        if let Some(last) = last_base(state.snapshot) {
            prompt = prompt.with_default(PromptInput::Pick(last));
        }
        return Ok(Step::Ask(prompt));
    };
    let points: Vec<[f64; 2]> = state
        .answers
        .iter()
        .filter_map(|a| point_of(state, &a.input))
        .map(|p| [p.x, p.y])
        .collect();
    if matches!(state.answer("next"), Some(PromptInput::Keyword(_))) {
        return done(serde_json::json!({"base": id(*base), "points": points}));
    }
    let mut prompt = Prompt::new("next", NEXT.message_id, two());
    if !points.is_empty() {
        prompt = prompt
            .or(Accept::keywords([option("end", OPTION_END, None)]))
            .with_default(PromptInput::Keyword("end".to_owned()));
    }
    Ok(Step::Ask(prompt))
}

/// Refuses a base the command would refuse.
fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Pick(id) => base_of(state.snapshot, *id).map(|_| ()),
        _ => accept_all(state, prompt, input),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "draftbuilder.dimension.baseline",
            BASELINE_LABEL,
            BASELINE_DESCRIPTION,
            baseline,
        )
        .with_prompt(machine(next, check)),
        spec(
            "draftbuilder.dimension.continue",
            CONTINUE_LABEL,
            CONTINUE_DESCRIPTION,
            continued,
        )
        .with_prompt(machine(next, check)),
    ]
}
