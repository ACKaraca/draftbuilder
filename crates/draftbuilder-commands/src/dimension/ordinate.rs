//! DIMORDINATE (`draftbuilder.dimension.ordinate`): the horizontal or the vertical distance of a point
//! from an origin, written at the end of a leader. The origin is that of the current user coordinate
//! system unless one is given.

use arc_base::{Error, Result};
use arc_command::{CommandSpec, Context, Prompt, PromptState, Step};
use arc_draft::dimension::{DefinitionPoint, Kind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{New, Told, add, associate, check, point, spec, style_of, two};
use crate::draw::create::{Created, Creator, machine, option};
use crate::error::{Message, codes};
use crate::precision::ucs;
use crate::tolerance::drafting;

/// What an ordinate dimension measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ordinate {
    /// The horizontal distance.
    X,
    /// The vertical distance.
    Y,
}

/// Parameters of `draftbuilder.dimension.ordinate`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionOrdinateParams {
    /// The point to measure, in drawing units.
    pub feature: [f64; 2],
    /// The end of the leader, where the text is, in drawing units.
    pub line: [f64; 2],
    /// What to measure; absent, a leader that runs up or down more than sideways measures `x`,
    /// another one `y`.
    #[serde(default)]
    pub ordinate: Option<Ordinate>,
    /// The point to measure from; absent, the origin of the current user coordinate system.
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    /// The text; `{}` or `<>` stands for the measured value.
    #[serde(default)]
    pub text: Option<String>,
    /// The name of a dimension style.
    #[serde(default)]
    pub style: Option<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-dimension-ordinate-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-dimension-ordinate-description",
};
const FEATURE: Message = Message {
    message_id: "db-cmd-dimension-ordinate-feature",
};
const OPTION_X: Message = Message {
    message_id: "db-cmd-dimension-option-ordinate-x",
};
const OPTION_Y: Message = Message {
    message_id: "db-cmd-dimension-option-ordinate-y",
};

fn run(ctx: &mut Context<'_>, p: DimensionOrdinateParams) -> Result<Created> {
    let snapshot = ctx.snapshot().clone();
    let feature = point("feature", p.feature)?;
    let line = point("line", p.line)?;
    let origin = if let Some(origin) = p.origin {
        point("origin", origin)?
    } else {
        let system = ucs::current(&snapshot);
        // The stored dimension measures along the axes of the world.
        if system.x_axis[1].abs() > drafting().angular || system.x_axis[0] < 0.0 {
            return Err(Error::new(codes::DIMENSION_ORDINATE_ROTATED));
        }
        point("origin", system.origin)?
    };
    let leader = line - feature;
    let kind = match p.ordinate {
        Some(Ordinate::X) => Kind::OrdinateX,
        Some(Ordinate::Y) => Kind::OrdinateY,
        None if leader.y.abs() > leader.x.abs() => Kind::OrdinateX,
        None => Kind::OrdinateY,
    };
    let mut points = vec![DefinitionPoint::free(origin)];
    points.extend(associate(&snapshot, &[feature])?);
    let new = New {
        kind,
        points,
        line,
        rotation: 0.0,
        text: p.text,
        style: style_of(&snapshot, p.style.as_deref())?,
    };
    let mut creator = Creator::new(&snapshot)?;
    add(ctx, &mut creator, new)?;
    Ok(creator.finish(ctx))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let told = Told::new(state);
    if let Some(prompt) = told.option_prompt() {
        return Ok(Step::Ask(prompt));
    }
    let Some(feature) = told.points.first() else {
        return Ok(Step::Ask(Prompt::new("feature", FEATURE.message_id, two())));
    };
    match told.points.get(1) {
        None => Ok(Told::line_prompt([
            option("x", OPTION_X, Some('x')),
            option("y", OPTION_Y, Some('y')),
        ])),
        Some(line) => told.finish(
            *line,
            serde_json::json!({
                "feature": [feature.x, feature.y], "ordinate": told.keywords.last()
            }),
        ),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec("draftbuilder.dimension.ordinate", LABEL, DESCRIPTION, run)
            .with_prompt(machine(next, check)),
    ]
}
