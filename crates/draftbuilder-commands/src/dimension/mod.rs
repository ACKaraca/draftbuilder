//! Dimension commands (area `dimension`): linear and aligned dimensions ([`linear`]: DIMLINEAR,
//! DIMALIGNED), angles ([`angular`]: DIMANGULAR), arc lengths ([`arc_length`]: DIMARC), radii and diameters ([`radial`]: DIMRADIUS,
//! DIMDIAMETER), ordinates ([`ordinate`]: DIMORDINATE), dimensions that go on from another one ([`chain`]: DIMBASELINE, DIMCONTINUE) and
//! dimension styles ([`style`]: DIMSTYLE), each as a product command
//! `draftbuilder.dimension.<name>`.
//!
//! The entity, its measurement and its association are the foundation's (`arc-draft`). A point that
//! lies on a key point of an entity when the dimension is made is associated with it, so the
//! dimension follows the entity. The rows of the capability document, with what each command
//! supports, are in `docs/architecture/overview.md`.

mod angular;
mod arc_length;
mod chain;
mod linear;
mod ordinate;
mod radial;
mod style;

use arc_base::math::Point2;
use arc_base::{Error, ObjectId, Result};
use arc_command::{
    Accept, Context, IdParam, KeywordOption, PointDims, Prompt, PromptInput, PromptState, Registry,
    Step,
};
use arc_doc::{Snapshot, Value};
use arc_draft::dimension::{DIMENSION, Definition, DefinitionPoint, Key, Kind, field, measure};
use arc_draft::style::DIM_STYLE;
use arc_draft::types::{ENTITIES, POINT};
use arc_draft_dxf::fields::Reader;
use arc_geom::Curve2;

use crate::draw::create::{Creator, done, option, point_of};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::curve_of;
use crate::text::{check_finite, style_named, text};
use crate::tolerance::drafting;
use crate::vocabulary::{Area, register_names};

/// The session key of the name of the dimension style DIMSTYLE set last, which the prompts use.
const CURRENT_STYLE: &str = "draftbuilder.remembered.dimension_style";

const LINE: Message = Message {
    message_id: "db-cmd-dimension-line",
};
const TEXT: Message = Message {
    message_id: "db-cmd-dimension-text",
};
const STYLE: Message = Message {
    message_id: "db-cmd-dimension-style-name",
};
const OPTION_TEXT: Message = Message {
    message_id: "db-cmd-dimension-option-text",
};
const OPTION_STYLE: Message = Message {
    message_id: "db-cmd-dimension-option-style",
};

/// A new dimension, its points already associated.
struct New {
    kind: Kind,
    points: Vec<DefinitionPoint>,
    line: Point2,
    rotation: f64,
    text: Option<String>,
    style: Option<ObjectId>,
}

/// Adds the dimension, after a check that it measures something.
fn add(ctx: &mut Context<'_>, creator: &mut Creator, new: New) -> Result<()> {
    let definition = Definition {
        kind: new.kind,
        points: new.points.iter().map(|p| p.position).collect(),
        line_position: new.line,
        text_position: None,
        rotation: new.rotation,
    };
    // An ordinate may be zero; what it needs is a leader.
    let extent = match new.kind {
        Kind::OrdinateX | Kind::OrdinateY => definition
            .points
            .get(1)
            .map_or(0.0, |feature| (new.line - feature).norm()),
        _ => measure(&definition, &drafting())?.abs(),
    };
    if extent <= drafting().linear {
        return Err(Error::new(arc_draft::error::codes::DIMENSION_DEGENERATE));
    }
    let points = new.points.iter().map(DefinitionPoint::to_value).collect();
    let mut fields = vec![
        (field::KIND, Value::Enum(new.kind as u32)),
        (field::POINTS, Value::List(points)),
        (field::LINE_POSITION, Value::Point2(new.line)),
        (field::ROTATION, Value::F64(new.rotation)),
    ];
    // `<>` is the placeholder of the drawing format, `{}` the foundation's.
    fields.extend(
        new.text
            .filter(|t| !t.is_empty())
            .map(|t| (field::TEXT_OVERRIDE, Value::String(t.replace("<>", "{}")))),
    );
    fields.extend(new.style.map(|id| (field::STYLE, Value::Reference(id))));
    creator.add(ctx, DIMENSION, fields)
}

/// The dimension style named, `None` when none is.
fn style_of(snapshot: &Snapshot, name: Option<&str>) -> Result<Option<ObjectId>> {
    name.map(|name| {
        style_named(snapshot, DIM_STYLE, name)
            .ok_or_else(|| Error::new(codes::DIMENSION_STYLE_UNKNOWN).with_detail("name", name))
    })
    .transpose()
}

/// A parameter point, checked.
fn point(field: &str, p: [f64; 2]) -> Result<Point2> {
    check_finite(field, &p)?;
    Ok(Point2::new(p[0], p[1]))
}

/// The definition point at `position` on the entity `object`.
fn on(object: ObjectId, key: Key, position: Point2) -> DefinitionPoint {
    DefinitionPoint {
        object: Some(object),
        key,
        ..DefinitionPoint::free(position)
    }
}

/// The key points of a curve: ends, middle, center and quadrants, and the vertices and segment
/// middles of a polyline.
fn key_points(id: ObjectId, curve: &Curve2) -> Vec<DefinitionPoint> {
    if let Curve2::Polyline(polyline) = curve {
        return (0..=2 * polyline.segment_count())
            .map(|half| {
                #[expect(clippy::cast_precision_loss, reason = "a count of stored vertices")]
                let parameter = half as f64 / 2.0;
                DefinitionPoint {
                    parameter,
                    ..on(id, Key::Parameter, curve.point_at(parameter))
                }
            })
            .collect();
    }
    let mut out = Vec::new();
    if !curve.is_closed() {
        out.extend(curve.start_point().map(|p| on(id, Key::Start, p)));
        out.extend(curve.end_point().map(|p| on(id, Key::End, p)));
        let (a, b) = curve.parameter_range();
        // A spline is not a curve a dimension can refer to.
        if a.is_finite() && b.is_finite() {
            out.push(on(id, Key::Mid, curve.point_at(f64::midpoint(a, b))));
        }
    }
    let round = match curve {
        Curve2::Circle(c) => Some((c.center(), c.radius())),
        Curve2::Arc(a) => Some((a.center(), a.radius())),
        Curve2::Ellipse(e) => Some((e.center(), 0.0)),
        Curve2::EllipticalArc(e) => Some((e.ellipse().center(), 0.0)),
        _ => None,
    };
    if let Some((center, radius)) = round {
        out.push(on(id, Key::Center, center));
        if radius > 0.0 {
            for (quadrant, x, y) in [(0, 1.0, 0.0), (1, 0.0, 1.0), (2, -1.0, 0.0), (3, 0.0, -1.0)] {
                let at = center + arc_base::math::Vector2::new(x, y) * radius;
                out.push(DefinitionPoint {
                    quadrant,
                    ..on(id, Key::Quadrant, at)
                });
            }
        }
    }
    out
}

/// The points as definition points: each associated with the entity of the current space that has a
/// key point there, the topmost one when several have, else free.
fn associate(snapshot: &Snapshot, points: &[Point2]) -> Result<Vec<DefinitionPoint>> {
    let near = drafting().linear;
    let space = crate::current_space(snapshot);
    let mut best: Vec<(Option<i64>, DefinitionPoint)> = points
        .iter()
        .map(|p| (None, DefinitionPoint::free(*p)))
        .collect();
    for key in ENTITIES {
        if *key == arc_draft::types::SPLINE {
            continue;
        }
        for (_, object) in snapshot.iter_type(key)? {
            if object.header.owner != space {
                continue;
            }
            let reader = Reader::new(snapshot.registry(), key, &object.values);
            let candidates = if *key == POINT {
                match reader.get("position") {
                    Some(Value::Point2(p)) => vec![on(object.id, Key::Start, *p)],
                    _ => Vec::new(),
                }
            } else {
                match curve_of(snapshot, object.id)? {
                    Some(curve) => key_points(object.id, &curve),
                    None => continue,
                }
            };
            let order = match object.values.get(arc_draft::types::entity::DRAW_ORDER) {
                Some(Some(Value::I64(order))) => *order,
                _ => 0,
            };
            for (point, slot) in points.iter().zip(&mut best) {
                if slot.0.is_some_and(|top| top >= order) {
                    continue;
                }
                if let Some(found) = candidates
                    .iter()
                    .find(|c| (c.position - *point).norm() <= near)
                {
                    *slot = (Some(order), found.clone());
                }
            }
        }
    }
    Ok(best.into_iter().map(|(_, point)| point).collect())
}

/// What the prompts of a dimension command have been told so far.
#[derive(Default)]
struct Told {
    points: Vec<Point2>,
    picks: Vec<ObjectId>,
    /// The keywords that ask for no value, in order.
    keywords: Vec<String>,
    /// The option whose value is asked next.
    pending: Option<String>,
    text: Option<String>,
    style: Option<String>,
    rotation: Option<f64>,
}

impl Told {
    fn new(state: &PromptState<'_>) -> Self {
        let mut told = Self::default();
        for answer in state.answers {
            match (answer.key.as_str(), &answer.input) {
                ("text", PromptInput::Text(text)) => told.text = Some(text.clone()),
                ("style", PromptInput::Text(name)) => told.style = Some(name.clone()),
                ("rotation", PromptInput::Angle(radians)) => told.rotation = Some(*radians),
                (_, PromptInput::Pick(id)) => told.picks.push(*id),
                (_, PromptInput::Keyword(k))
                    if ["text", "style", "rotated"].contains(&k.as_str()) =>
                {
                    told.pending = Some(k.clone());
                    continue;
                }
                (_, PromptInput::Keyword(k)) => told.keywords.push(k.clone()),
                (_, input) => told.points.extend(point_of(state, input)),
            }
            told.pending = None;
        }
        // A style of another drawing is not one of this drawing.
        told.style = told.style.or_else(|| {
            let name = state.setting(CURRENT_STYLE)?.as_str()?.to_owned();
            style_named(state.snapshot, DIM_STYLE, &name).map(|_| name)
        });
        told
    }

    /// The prompt of the option that waits for its value.
    fn option_prompt(&self) -> Option<Prompt> {
        Some(match self.pending.as_deref()? {
            "text" => Prompt::new("text", TEXT.message_id, text(0))
                .with_default(PromptInput::Text(String::new())),
            "style" => Prompt::new("style", STYLE.message_id, text(1)),
            "rotated" => Prompt::new(
                "rotation",
                linear::ROTATION.message_id,
                Accept::Angle {
                    min: None,
                    max: None,
                },
            ),
            _ => return None,
        })
    }

    /// The prompt of the position of the dimension line, with the options `more`.
    fn line_prompt(more: impl IntoIterator<Item = KeywordOption>) -> Step {
        let mut options = vec![
            option("text", OPTION_TEXT, Some('t')),
            option("style", OPTION_STYLE, Some('s')),
        ];
        options.extend(more);
        Step::Ask(Prompt::new("line", LINE.message_id, two()).or(Accept::keywords(options)))
    }

    /// The parameters: `values` with the position of the line, the text and the style.
    fn finish(&self, line: Point2, mut values: serde_json::Value) -> Result<Step> {
        values["line"] = serde_json::json!([line.x, line.y]);
        values["text"] = serde_json::json!(self.text);
        values["style"] = serde_json::json!(self.style);
        done(values)
    }
}

/// The accept of a point of the plane.
fn two() -> Accept {
    Accept::Point {
        dims: PointDims::Two,
    }
}

fn pick(types: &[&str]) -> Accept {
    Accept::Pick {
        types: types.iter().map(|t| (*t).to_owned()).collect(),
    }
}

/// Refuses an unknown style where it is typed.
fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match input {
        PromptInput::Text(name) if prompt.key == "style" => {
            style_of(state.snapshot, Some(name)).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// An identifier as a parameter.
fn id(object: ObjectId) -> IdParam {
    IdParam(object)
}

/// Registers the commands of the area and applies its names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    let specs = linear::specs()
        .into_iter()
        .chain(angular::specs())
        .chain(arc_length::specs())
        .chain(radial::specs())
        .chain(ordinate::specs())
        .chain(chain::specs())
        .chain(style::specs());
    for command in specs {
        registry.register(command)?;
    }
    register_names(registry, Area::Dimension)
}
