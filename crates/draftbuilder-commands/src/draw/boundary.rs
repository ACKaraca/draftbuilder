//! BOUNDARY (`draftbuilder.draw.boundary`, typed `BOUNDARY`, alias `BO`): draws the outline of the area
//! around a point as new closed objects: a polyline of the segments and arcs, or a circle or an ellipse
//! when that alone is the outline. The outlines of the islands in the area are drawn too. The objects
//! around the area stay as they are and the new ones do not follow them.

use arc_base::math::Point2;
use arc_base::{Limits, Result};
use arc_command::{
    Accept, CommandSpec, Context, KeywordOption, Prompt, PromptInput, PromptState, Step,
};
use arc_geom::trace::{IslandMode, trace_region};
use arc_geom::{Composite2, Curve2, CurveFlatten, Loop2, Polyline2, PolylineVertex};
use schemars::JsonSchema;
use serde::Deserialize;

use super::create::{
    Created, Creator, OPTION_END, answers, done, keyword_of, machine, option, point_of,
};
use crate::error::Message;
use crate::hatch::create::candidates;
use crate::modify::join::chain_curve;
use crate::modify::point;
use crate::text::check_finite;
use crate::tolerance::drafting;

/// Parameters of `draftbuilder.draw.boundary`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoundaryParams {
    /// A point inside each area, in drawing units.
    #[schemars(length(min = 1, max = 1000))]
    pub points: Vec<[f64; 2]>,
    /// Whether the islands in an area get an outline too; true when absent.
    #[serde(default)]
    pub islands: Option<bool>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-draw-boundary-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-draw-boundary-description",
};
const POINT: Message = Message {
    message_id: "db-cmd-draw-boundary-point",
};
const OPTION_ISLANDS: Message = Message {
    message_id: "db-cmd-draw-boundary-option-islands",
};
const OPTION_NO_ISLANDS: Message = Message {
    message_id: "db-cmd-draw-boundary-option-no-islands",
};

/// The outlines of the area around `pick`, the outer one first.
fn outlines(all: &[Curve2], pick: Point2, islands: bool) -> Result<Vec<Curve2>> {
    let mode = if islands {
        IslandMode::Outermost
    } else {
        IslandMode::Ignore
    };
    let region = trace_region(all, pick, mode, &drafting(), &Limits::DEFAULT)?;
    let loops = region
        .parts()
        .iter()
        .flat_map(|part| std::iter::once(part.outer()).chain(part.holes()));
    loops.map(outline).collect()
}

/// `edges` as one closed curve. The parts of an ellipse become short segments.
fn outline(edges: &Loop2) -> Result<Curve2> {
    if let [whole @ (Curve2::Circle(_) | Curve2::Ellipse(_) | Curve2::Polyline(_))] = edges.curves()
    {
        return Ok(whole.clone());
    }
    let exact = Composite2::new(edges.curves().to_vec(), &drafting())
        .ok()
        .and_then(|chain| chain_curve(&chain, &drafting()));
    if let Some(curve) = exact {
        return Ok(curve);
    }
    let mut vertices = Vec::new();
    for edge in edges.curves() {
        if let Some(part) = Composite2::new(vec![edge.clone()], &drafting())
            .ok()
            .and_then(|chain| chain.to_polyline())
        {
            let count = part.vertices().len();
            vertices.extend(part.vertices().iter().take(count - 1).copied());
            continue;
        }
        let points = edge.flatten_with(&drafting(), &Limits::DEFAULT)?;
        let count = points.len().saturating_sub(1);
        let straight = |p: &Point2| PolylineVertex::new(*p, 0.0);
        vertices.extend(points.iter().take(count).map(straight));
    }
    Polyline2::new(vertices, true).map(Curve2::Polyline)
}

fn run(ctx: &mut Context<'_>, p: BoundaryParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let all: Vec<Curve2> = candidates(&snapshot)?.into_iter().map(|(_, c)| c).collect();
    let mut creator = Creator::new(&snapshot)?;
    for at in &p.points {
        check_finite("points", at)?;
        let pick = Point2::new(at[0], at[1]);
        for curve in outlines(&all, pick, p.islands.unwrap_or(true))? {
            creator.curve(ctx, &curve)?;
        }
        ctx.checkpoint()?;
    }
    Ok(creator.finish(ctx))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let (mut points, mut islands, mut ended) = (Vec::new(), true, false);
    for input in answers(state) {
        match keyword_of(input) {
            Some("islands") => islands = true,
            Some("no_islands") => islands = false,
            Some(_) => ended = true,
            None => points.extend(point_of(state, input).map(|p| [p.x, p.y])),
        }
    }
    if ended {
        return done(serde_json::json!({"points": points, "islands": islands}));
    }
    let mut words: Vec<KeywordOption> = vec![if islands {
        option("no_islands", OPTION_NO_ISLANDS, Some('i'))
    } else {
        option("islands", OPTION_ISLANDS, Some('i'))
    }];
    let mut prompt = Prompt::new("point", POINT.message_id, point());
    if !points.is_empty() {
        words.push(option("end", OPTION_END, None));
        prompt = prompt.with_default(PromptInput::Keyword("end".to_owned()));
    }
    Ok(Step::Ask(prompt.or(Accept::keywords(words))))
}

/// Refuses a point that nothing encloses where it is given.
fn check(state: &PromptState<'_>, _: &Prompt, input: &PromptInput) -> Result<()> {
    let Some(pick) = point_of(state, input) else {
        return Ok(());
    };
    let all: Vec<Curve2> = candidates(state.snapshot)?
        .into_iter()
        .map(|(_, c)| c)
        .collect();
    outlines(&all, pick, true).map(|_| ())
}

/// The commands of the family.
pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        super::spec("draftbuilder.draw.boundary", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
