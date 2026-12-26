//! HATCH (`draftbuilder.hatch.create`): fills the smallest area around each point, or the areas that
//! closed objects bound. Each area is a hatch of its own.

use arc_base::math::Point2;
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{
    Accept, CommandSpec, Context, IdParam, PointDims, Prompt, PromptInput, PromptState, Step,
};
use arc_doc::{Snapshot, Value};
use arc_draft::hatch::{HATCH, field, loops_of_region, object_value, resolve};
use arc_draft::order::Place;
use arc_draft::types::{ARC, CIRCLE, ELLIPSE, ELLIPTICAL_ARC, LINE, POLYLINE, entity};
use arc_geom::trace::{IslandMode, trace_region};
use arc_geom::{Curve2, CurveProject, Region, build_region, join};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Fill, Island, PATTERN, SOLID, Told, check_numbers, check_option, current_pattern, fill_fields,
    named, option_prompt, options, spec,
};
use crate::draw::create::{Created, Creator, OPTION_END, done, machine, option, point_of};
use crate::error::{Message, codes};
use crate::modify::order::{members, place};
use crate::modify::{curve_of, entities, entity_key, selection_answer};
use crate::select::candidates::{default_layer, entities_of, flag, layer_hidden, reference};
use crate::settings::remember::{HATCH_ANGLE, HATCH_SCALE, offered, store};
use crate::text::{check_finite, invalid};
use crate::tolerance::drafting;

/// The kinds that bound a hatch.
const BOUNDARY: [&str; 6] = [LINE, ARC, CIRCLE, ELLIPSE, ELLIPTICAL_ARC, POLYLINE];

/// The areas to fill.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum HatchArea {
    /// The smallest area around each point that visible lines, arcs, circles, ellipses and polylines
    /// enclose.
    Points {
        /// The points, in drawing units.
        #[schemars(length(min = 1, max = 1000))]
        points: Vec<[f64; 2]>,
    },
    /// The areas inside closed objects, or objects whose ends meet, as one hatch.
    Objects {
        /// The objects.
        #[schemars(length(min = 1, max = 4096))]
        objects: Vec<IdParam>,
    },
}

/// Where a new hatch goes in the draw order.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HatchPlace {
    /// Directly below its boundary.
    #[default]
    BehindBoundary,
    /// Directly above its boundary.
    InFrontOfBoundary,
    /// Below every other entity.
    Back,
    /// Above every other entity.
    Front,
}

/// Parameters of `draftbuilder.hatch.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HatchParams {
    /// The areas to fill.
    pub area: HatchArea,
    /// What fills them.
    pub fill: Fill,
    /// The scale of the pattern, above zero; 1 when absent.
    #[serde(default)]
    pub scale: Option<f64>,
    /// The angle of the pattern in radians; 0 when absent.
    #[serde(default)]
    pub angle: Option<f64>,
    /// The point the pattern starts at, in drawing units; the origin of the drawing when absent.
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    /// What nested areas become.
    #[serde(default)]
    pub island: Island,
    /// Whether the hatch follows its boundary; true when absent.
    #[serde(default)]
    pub associative: Option<bool>,
    /// Where the hatch goes in the draw order.
    #[serde(default)]
    pub place: HatchPlace,
}

const LABEL: Message = Message {
    message_id: "db-cmd-hatch-create-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-hatch-create-description",
};
const POINT: Message = Message {
    message_id: "db-cmd-hatch-point",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-hatch-objects",
};
const OPTION_OBJECTS: Message = Message {
    message_id: "db-cmd-hatch-option-objects",
};

/// The boundary of a new hatch.
struct Boundary {
    region: Region,
    objects: Vec<ObjectId>,
    pick: Option<Point2>,
}

/// The region that the closed chains of `curves` bound, `None` when one is open or they cross.
fn closed_region(curves: &[Curve2]) -> Option<Region> {
    let chains = join(curves, &drafting()).ok()?.chains;
    let chains: Vec<_> = chains.into_iter().map(|(chain, _)| chain).collect();
    if !chains.iter().all(arc_geom::Composite2::is_closed) {
        return None;
    }
    build_region(&chains, &drafting(), &Limits::DEFAULT).ok()
}

/// The number of loops of a region and its area.
fn size(region: &Region) -> (usize, f64) {
    let parts = region.parts().iter();
    parts.fold((0, 0.0), |(count, area), part| {
        let holes: f64 = part.holes().iter().map(|h| h.signed_area().abs()).sum();
        (
            count + 1 + part.holes().len(),
            area + part.outer().signed_area().abs() - holes,
        )
    })
}

fn same_size(a: &Region, b: &Region) -> bool {
    let ((loops_a, a), (loops_b, b)) = (size(a), size(b));
    loops_a == loops_b && (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// The entities of the current space that can bound an area: the visible curves on visible layers.
pub(crate) fn candidates(snapshot: &Snapshot) -> Result<Vec<(ObjectId, Curve2)>> {
    let space = crate::current_space(snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let default = default_layer(snapshot);
    let mut ids = entities_of(snapshot, space);
    ids.sort_unstable();
    let mut out = Vec::new();
    for id in ids {
        let layer = reference(snapshot, id, entity::LAYER).or(default);
        if !BOUNDARY.contains(&entity_key(snapshot, id)?.as_str())
            || flag(snapshot, id, entity::VISIBLE) == Some(false)
            || layer.is_some_and(|l| layer_hidden(snapshot, l))
        {
            continue;
        }
        out.extend(curve_of(snapshot, id)?.map(|curve| (id, curve)));
    }
    Ok(out)
}

/// The boundary around `pick`, with only the entities that contribute to it: a hatch that referred to
/// the others would change with them and keep them from being erased.
fn around(all: &[(ObjectId, Curve2)], pick: Point2, island: IslandMode) -> Result<Boundary> {
    let trace =
        |curves: &[Curve2]| trace_region(curves, pick, island, &drafting(), &Limits::DEFAULT);
    let curves: Vec<Curve2> = all.iter().map(|(_, c)| c.clone()).collect();
    let region = trace(&curves)?;
    let mut used = std::collections::BTreeSet::new();
    for part in region.parts() {
        for edge in std::iter::once(part.outer())
            .chain(part.holes())
            .flat_map(arc_geom::Loop2::curves)
        {
            let (a, b) = edge.parameter_range();
            let middle = edge.point_at(f64::midpoint(a, b));
            let mut nearest = (f64::INFINITY, 0);
            for (index, curve) in curves.iter().enumerate() {
                let distance = (curve.closest_point(middle, &drafting())?.point - middle).norm();
                if distance < nearest.0 {
                    nearest = (distance, index);
                }
            }
            used.insert(nearest.1);
        }
    }
    let mut kept: Vec<usize> = used.into_iter().collect();
    let picked = |kept: &[usize]| -> Vec<Curve2> {
        kept.iter()
            .filter_map(|i| curves.get(*i).cloned())
            .collect()
    };
    if !trace(&picked(&kept)).is_ok_and(|again| same_size(&again, &region)) {
        kept = (0..curves.len()).collect();
    }
    // Closed entities that bound the area by themselves need no point, which an edit could leave
    // outside.
    let closed = closed_region(&picked(&kept)).is_some_and(|r| same_size(&r, &region));
    Ok(Boundary {
        region,
        objects: kept
            .iter()
            .filter_map(|i| all.get(*i).map(|(id, _)| *id))
            .collect(),
        pick: (!closed).then_some(pick),
    })
}

/// The boundaries of the areas asked for.
fn boundaries(ctx: &Context<'_>, area: &HatchArea, island: IslandMode) -> Result<Vec<Boundary>> {
    let snapshot = ctx.snapshot();
    match area {
        HatchArea::Points { points } => {
            let all = candidates(snapshot)?;
            points
                .iter()
                .map(|p| {
                    check_finite("points", p)?;
                    around(&all, Point2::new(p[0], p[1]), island)
                })
                .collect()
        }
        HatchArea::Objects { objects } => {
            let objects = entities(snapshot, ctx.limits(), objects)?;
            let mut curves = Vec::with_capacity(objects.len());
            for id in &objects {
                if !BOUNDARY.contains(&entity_key(snapshot, *id)?.as_str()) {
                    return Err(invalid("objects"));
                }
                curves.extend(curve_of(snapshot, *id)?);
            }
            let region = closed_region(&curves)
                .ok_or_else(|| Error::new(arc_draft::error::codes::HATCH_BOUNDARY_INVALID))?;
            Ok(vec![Boundary {
                region,
                objects,
                pick: None,
            }])
        }
    }
}

fn run(ctx: &mut Context<'_>, p: HatchParams) -> Result<Created> {
    check_numbers(p.scale, p.angle)?;
    if let Some(origin) = p.origin {
        check_finite("origin", &origin)?;
    }
    let boundaries = boundaries(ctx, &p.area, p.island.mode())?;
    let snapshot = ctx.snapshot().clone();
    let [(_, kind), (_, pattern), (_, inline)] = fill_fields(ctx, &p.fill)?;
    let mut creator = Creator::new(&snapshot)?;
    for boundary in &boundaries {
        let loops = loops_of_region(&boundary.region, &drafting())?;
        let origin = p.origin.unwrap_or_default();
        let mut fields = vec![
            (field::LOOPS, Value::List(loops)),
            (field::ISLAND, Value::Enum(p.island as u32)),
            (field::SCALE, Value::F64(p.scale.unwrap_or(1.0))),
            (field::ANGLE, Value::F64(p.angle.unwrap_or(0.0))),
            (
                field::ORIGIN,
                Value::Point2(Point2::new(origin[0], origin[1])),
            ),
        ];
        fields.extend(kind.clone().map(|v| (field::KIND, v)));
        fields.extend(pattern.clone().map(|v| (field::PATTERN, v)));
        fields.extend(inline.clone().map(|v| (field::INLINE, v)));
        if p.associative.unwrap_or(true) {
            let objects = boundary.objects.iter().copied().map(object_value).collect();
            fields.push((field::OBJECTS, Value::List(objects)));
            fields.extend(boundary.pick.map(|q| (field::PICK, Value::Point2(q))));
        }
        creator.add(ctx, HATCH, fields)?;
    }
    let created = creator.finish(ctx);
    for (IdParam(id), boundary) in created.ids.iter().zip(&boundaries) {
        // The boundary is read back as the drawing will read it.
        let options = arc_draft::display::DisplayOptions::default();
        resolve(ctx.txn()?.snapshot(), *id, &options)?;
        put(ctx, *id, &boundary.objects, p.place)?;
    }
    let name = match &p.fill {
        Fill::Solid => Some(SOLID),
        Fill::Named { name } => Some(name.as_str()),
        Fill::Lines { .. } => None,
    };
    if let Some(name) = name {
        // A full settings store never fails the command.
        let _ = ctx.set_setting(PATTERN, serde_json::json!(name));
    }
    if p.fill != Fill::Solid {
        store(ctx, HATCH_SCALE, p.scale.unwrap_or(1.0));
        store(ctx, HATCH_ANGLE, p.angle.unwrap_or(0.0));
    }
    Ok(created)
}

/// Puts the new hatch at its place in the draw order.
fn put(
    ctx: &mut Context<'_>,
    id: ObjectId,
    boundary: &[ObjectId],
    wanted: HatchPlace,
) -> Result<()> {
    let snapshot = ctx.txn()?.snapshot().clone();
    let Some(space) = snapshot.get(snapshot.resolve(id)?)?.header.owner else {
        return Ok(());
    };
    let sorted = arc_draft::order::sorted(&members(&snapshot, space));
    let mut own = sorted
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| boundary.contains(id));
    let target = match wanted {
        HatchPlace::BehindBoundary => own.next().map(Place::Below),
        HatchPlace::InFrontOfBoundary => own.next_back().map(Place::Above),
        HatchPlace::Back => Some(Place::Back),
        HatchPlace::Front => None,
    };
    target.map_or(Ok(()), |target| place(ctx, space, &[id], target))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    if let Some(prompt) = option_prompt(state) {
        return Ok(Step::Ask(match prompt.key.as_str() {
            "scale" => {
                let one = arc_base::Quantity::new(1.0, arc_base::Dimension::NONE);
                offered(
                    state,
                    HATCH_SCALE,
                    prompt.with_default(PromptInput::Number(one)),
                )
            }
            "angle" => offered(
                state,
                HATCH_ANGLE,
                prompt.with_default(PromptInput::Angle(0.0)),
            ),
            _ => prompt,
        }));
    }
    let told = Told::new(state);
    let chosen = |word: &str| {
        let is = |a: &arc_command::Answer| matches!(&a.input, PromptInput::Keyword(k) if a.key == "point" && k == word);
        state.answers.iter().any(is)
    };
    let points: Vec<[f64; 2]> = state
        .answers
        .iter()
        .filter_map(|a| point_of(state, &a.input))
        .map(|p| [p.x, p.y])
        .collect();
    let area = if chosen("objects") {
        let Some(objects) = selection_answer(state, "objects") else {
            let types = Accept::Selection {
                min: 1,
                max: Some(4096),
                types: BOUNDARY.iter().map(|k| (*k).to_owned()).collect(),
            };
            return Ok(Step::Ask(Prompt::new("objects", OBJECTS.message_id, types)));
        };
        serde_json::json!({"mode": "objects", "objects": objects})
    } else if chosen("end") {
        serde_json::json!({"mode": "points", "points": points})
    } else {
        let mut words = options();
        let accept = Accept::Point {
            dims: PointDims::Two,
        };
        let prompt = Prompt::new("point", POINT.message_id, accept);
        if points.is_empty() {
            words.push(option("objects", OPTION_OBJECTS, Some('o')));
            return Ok(Step::Ask(prompt.or(Accept::keywords(words))));
        }
        words.push(option("end", OPTION_END, None));
        let end = PromptInput::Keyword("end".to_owned());
        return Ok(Step::Ask(
            prompt.or(Accept::keywords(words)).with_default(end),
        ));
    };
    let last = |key: &str| state.setting(key).and_then(|v| v.as_f64());
    done(serde_json::json!({
        "area": area,
        "fill": told.fill.unwrap_or_else(|| named(&current_pattern(state))),
        "scale": told.scale.or_else(|| last(HATCH_SCALE)),
        "angle": told.angle.or_else(|| last(HATCH_ANGLE)),
        "island": told.island.unwrap_or_else(|| "alternating".to_owned()),
    }))
}

/// Refuses a point that nothing encloses where it is given.
fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match point_of(state, input) {
        Some(point) if prompt.key == "point" => {
            around(&candidates(state.snapshot)?, point, IslandMode::Alternating).map(|_| ())
        }
        _ => check_option(state, prompt, input),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.hatch.create", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
