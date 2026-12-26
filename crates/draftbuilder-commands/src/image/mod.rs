//! Raster images: IMAGEATTACH (`draftbuilder.image.attach`) shows an image file in the drawing, IMAGECLIP
//! (`draftbuilder.image.clip`) shows a part of it, IMAGEADJUST (`draftbuilder.image.adjust`) sets its
//! brightness, contrast, fade and transparency, and IMAGEFRAME (`draftbuilder.image.frame`) shows or hides
//! the frames of all images. Reading the files is in [`files`].

mod files;

use arc_base::math::{Point2, Vector2};
use arc_base::{Error, ObjectId, Result};
use arc_command::{
    Accept, Context, IdParam, Permission, Prompt, PromptInput, PromptState, Registry, Step,
};
use arc_doc::{FieldPath, Snapshot, Value};
use arc_draft::image::{IMAGE, Placed as PlacedImage, field, values};
use arc_geom::{Curve2, Polyline2, PolylineVertex};
use schemars::JsonSchema;
use serde::Deserialize;

pub use files::of;

use crate::block::insert::{Placed, check as check_place, check_placed, placement};
use crate::draw::create::{
    Created, Creator, OPTION_END, accept_all, answers, done, from_meters, keyword_of, machine,
    option, point_of,
};
use crate::draw::geometry::coincident;
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::modify::transform::Changed;
use crate::modify::{
    entities, entity_key, keyword_answer, number_answer, point, refuse_locked, replace_geometry,
    selection_answer,
};
use crate::text::{check_finite, invalid, text};
use crate::vocabulary::{Area, register_names};

/// The identifier of the command IMAGEATTACH runs.
pub const ATTACH: &str = "draftbuilder.image.attach";

/// An image with the scale 1 has the size it has at 96 pixels per inch.
const METERS_PER_PIXEL: f64 = 0.0254 / 96.0;
/// The most corners of a clip.
const MAX_CORNERS: usize = 10_000;

/// Parameters of `draftbuilder.image.attach`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachParams {
    /// The absolute path of the PNG, JPEG, TIFF or BMP file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The lower left corners in drawing units, one image each.
    #[schemars(length(min = 1, max = 10000))]
    pub points: Vec<[f64; 2]>,
    /// The scale along the axes, not zero; a negative one mirrors. 1, when absent, is the size at 96
    /// pixels per inch.
    #[serde(default)]
    pub scale: Option<[f64; 2]>,
    /// The rotation in radians; 0 when absent.
    #[serde(default)]
    pub rotation: Option<f64>,
}

/// Parameters of `draftbuilder.image.clip`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipParams {
    /// The image.
    pub object: IdParam,
    /// The corners of the part to show in drawing units: two opposite corners of a rectangle or the
    /// corners of a polygon. None shows the whole image. A corner outside the image moves to its edge.
    #[serde(default)]
    #[schemars(length(max = 10000))]
    pub points: Vec<[f64; 2]>,
}

/// Parameters of `draftbuilder.image.adjust`. A value that is absent stays.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdjustParams {
    /// The images; the selection keywords are accepted.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The brightness from 0 to 100; 50 is that of the file.
    #[serde(default)]
    #[schemars(range(max = 100))]
    pub brightness: Option<u8>,
    /// The contrast from 0 to 100; 50 is that of the file.
    #[serde(default)]
    #[schemars(range(max = 100))]
    pub contrast: Option<u8>,
    /// How far the image fades into the background, from 0 to 100.
    #[serde(default)]
    #[schemars(range(max = 100))]
    pub fade: Option<u8>,
    /// Whether transparent pixels show what is behind the image.
    #[serde(default)]
    pub transparent: Option<bool>,
}

/// Parameters of `draftbuilder.image.frame`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameParams {
    /// Whether the images of the drawing show their frames.
    pub shown: bool,
}

const ATTACH_LABEL: Message = Message {
    message_id: "db-cmd-image-attach-label",
};
const ATTACH_DESCRIPTION: Message = Message {
    message_id: "db-cmd-image-attach-description",
};
const CLIP_LABEL: Message = Message {
    message_id: "db-cmd-image-clip-label",
};
const CLIP_DESCRIPTION: Message = Message {
    message_id: "db-cmd-image-clip-description",
};
const ADJUST_LABEL: Message = Message {
    message_id: "db-cmd-image-adjust-label",
};
const ADJUST_DESCRIPTION: Message = Message {
    message_id: "db-cmd-image-adjust-description",
};
const FRAME_LABEL: Message = Message {
    message_id: "db-cmd-image-frame-label",
};
const FRAME_DESCRIPTION: Message = Message {
    message_id: "db-cmd-image-frame-description",
};
const PATH: Message = Message {
    message_id: "db-cmd-image-path",
};
const OBJECT: Message = Message {
    message_id: "db-cmd-image-object",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-image-objects",
};
const CORNER: Message = Message {
    message_id: "db-cmd-image-corner",
};
const NEXT_CORNER: Message = Message {
    message_id: "db-cmd-image-next-corner",
};
const BRIGHTNESS: Message = Message {
    message_id: "db-cmd-image-brightness",
};
const CONTRAST: Message = Message {
    message_id: "db-cmd-image-contrast",
};
const FADE: Message = Message {
    message_id: "db-cmd-image-fade",
};
const TRANSPARENT: Message = Message {
    message_id: "db-cmd-image-transparent",
};
const SHOWN: Message = Message {
    message_id: "db-cmd-image-frames",
};
const OPTION_WHOLE: Message = Message {
    message_id: "db-cmd-image-option-whole",
};
const OPTION_ON: Message = Message {
    message_id: "db-cmd-image-option-on",
};
const OPTION_OFF: Message = Message {
    message_id: "db-cmd-image-option-off",
};

/// The images of the drawing, in its spaces and blocks.
fn all(snapshot: &Snapshot) -> Vec<ObjectId> {
    let images = snapshot.iter_type(IMAGE).into_iter().flatten();
    images.map(|(_, object)| object.id).collect()
}

/// Has every image drawn again, from its file as it is now: an image that was written counts as changed.
pub(crate) fn redraw(ctx: &mut Context<'_>) -> Result<()> {
    let ids = all(ctx.snapshot());
    let shown = Value::Bool(framed(ctx.snapshot()));
    for id in ids {
        ctx.txn()?
            .modify(id, FieldPath::new("frame"), Some(shown.clone()))?;
    }
    Ok(())
}

/// Whether the frames of the images are shown: one setting for a drawing.
fn framed(snapshot: &Snapshot) -> bool {
    let first = snapshot.iter_type(IMAGE).ok().and_then(|mut i| i.next());
    first.is_none_or(|(_, o)| !matches!(o.values.get(field::FRAME), Some(Some(Value::Bool(false)))))
}

fn placed(snapshot: &Snapshot, id: ObjectId) -> Result<PlacedImage> {
    if entity_key(snapshot, id)? != IMAGE {
        return Err(Error::new(codes::GEOMETRY_UNSUPPORTED).with_detail("id", id.to_string()));
    }
    PlacedImage::from_values(&snapshot.get(snapshot.resolve(id)?)?.values)
}

fn attach(ctx: &mut Context<'_>, p: AttachParams) -> Result<Created> {
    let place = Placed {
        points: &p.points,
        scale: p.scale,
        rotation: p.rotation,
    };
    let ([x, y], rotation) = check_placed(&place)?;
    let snapshot = ctx.snapshot().clone();
    let space = crate::model_space(&snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let pixels = files::admit(ctx.session(), space, &p.path)?;
    let size = |n: u32| from_meters(&snapshot, f64::from(n) * METERS_PER_PIXEL);
    let (sin, cos) = rotation.sin_cos();
    let width = Vector2::new(cos, sin) * (size(pixels[0]) * x);
    let height = Vector2::new(-sin, cos) * (size(pixels[1]) * y);
    let frame = framed(&snapshot);
    let mut creator = Creator::new(&snapshot)?;
    for at in &p.points {
        check_finite("points", at)?;
        let mut fields = values(&p.path, Point2::new(at[0], at[1]), width, height, pixels)?;
        fields.push((field::FRAME, Value::Bool(frame)));
        creator.add(ctx, IMAGE, fields)?;
    }
    Ok(creator.finish(ctx))
}

fn clip(ctx: &mut Context<'_>, p: ClipParams) -> Result<Changed> {
    let IdParam(id) = p.object;
    let snapshot = ctx.snapshot().clone();
    refuse_locked(&snapshot, &[id])?;
    let image = placed(&snapshot, id)?;
    for point in &p.points {
        check_finite("points", point)?;
    }
    let corners: Vec<Point2> = match p.points[..] {
        [] => [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
            .map(|unit| image.at(unit))
            .to_vec(),
        [[x0, y0], [x1, y1]] => [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
            .map(|[x, y]| Point2::new(x, y))
            .to_vec(),
        [_] => return Err(invalid("points")),
        ref points if points.len() > MAX_CORNERS => return Err(invalid("points")),
        ref points => points.iter().map(|[x, y]| Point2::new(*x, *y)).collect(),
    };
    let mut kept: Vec<Point2> = corners
        .into_iter()
        .map(|p| image.at(image.unit(p).map(|v| v.clamp(0.0, 1.0))))
        .collect();
    kept.dedup_by(|a, b| coincident(*a, *b));
    if let (Some(first), Some(last)) = (kept.first(), kept.last())
        && kept.len() > 1
        && coincident(*first, *last)
    {
        kept.pop();
    }
    let area: f64 = kept
        .iter()
        .zip(kept.iter().cycle().skip(1))
        .map(|(a, b)| 0.5 * (a.x * b.y - b.x * a.y))
        .sum();
    let linear = crate::tolerance::drafting().linear;
    if kept.len() < 3 || area.abs() <= linear * linear {
        return Err(invalid("points"));
    }
    let vertices = kept.into_iter().map(|p| PolylineVertex::new(p, 0.0));
    let boundary = Polyline2::new(vertices.collect(), true)?;
    replace_geometry(ctx, id, &Curve2::Polyline(boundary))?;
    ctx.set_selection(vec![id])?;
    Ok(Changed {
        objects: vec![IdParam(id)],
    })
}

fn adjust(ctx: &mut Context<'_>, p: AdjustParams) -> Result<Changed> {
    let ids = entities(ctx.snapshot(), ctx.limits(), &p.objects)?;
    let snapshot = ctx.snapshot().clone();
    refuse_locked(&snapshot, &ids)?;
    for id in &ids {
        placed(&snapshot, *id)?;
    }
    let mut changes = Vec::new();
    for (name, value) in [
        ("brightness", p.brightness),
        ("contrast", p.contrast),
        ("fade", p.fade),
    ] {
        match value {
            Some(101..) => return Err(invalid(name)),
            Some(v) => changes.push((name, Value::I64(i64::from(v)))),
            None => {}
        }
    }
    changes.extend(p.transparent.map(|t| ("transparent", Value::Bool(t))));
    let txn = ctx.txn()?;
    for id in &ids {
        for (name, value) in &changes {
            txn.modify(*id, FieldPath::new(*name), Some(value.clone()))?;
        }
    }
    ctx.set_selection(ids.clone())?;
    Ok(Changed {
        objects: ids.into_iter().map(IdParam).collect(),
    })
}

fn frame(ctx: &mut Context<'_>, p: FrameParams) -> Result<Changed> {
    let ids = all(ctx.snapshot());
    let txn = ctx.txn()?;
    for id in &ids {
        txn.modify(*id, FieldPath::new("frame"), Some(Value::Bool(p.shown)))?;
    }
    Ok(Changed {
        objects: ids.into_iter().map(IdParam).collect(),
    })
}

fn attach_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1))));
    };
    match placement(state, Vec::new()) {
        Ok(given) => given.with(serde_json::json!({"path": path})),
        Err(prompt) => Ok(Step::Ask(*prompt)),
    }
}

fn clip_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Pick(object)) = state.answer("object") else {
        let types = vec![IMAGE.to_owned()];
        let prompt = Prompt::new("object", OBJECT.message_id, Accept::Pick { types });
        return Ok(Step::Ask(prompt));
    };
    let has = |word: &str| answers(state).any(|input| keyword_of(input) == Some(word));
    let points: Vec<[f64; 2]> = answers(state)
        .filter_map(|input| point_of(state, input))
        .map(|p| [p.x, p.y])
        .collect();
    if has("whole") || (has("end") && points.len() > 1) {
        return done(serde_json::json!({"object": object.to_string(), "points": points}));
    }
    let prompt = if points.is_empty() {
        Prompt::new("point", CORNER.message_id, point()).or(Accept::keywords([option(
            "whole",
            OPTION_WHOLE,
            Some('w'),
        )]))
    } else {
        let prompt = Prompt::new("point", NEXT_CORNER.message_id, point());
        if points.len() > 1 {
            prompt
                .or(Accept::keywords([option("end", OPTION_END, None)]))
                .with_default(PromptInput::Keyword("end".to_owned()))
        } else {
            prompt
        }
    };
    Ok(Step::Ask(prompt))
}

/// The prompt for one of two words, with the present one as the default.
fn on_off(key: &str, message: Message, on: bool) -> Step {
    let words = [
        option("on", OPTION_ON, Some('o')),
        option("off", OPTION_OFF, Some('f')),
    ];
    let now = if on { "on" } else { "off" };
    Step::Ask(
        Prompt::new(key, message.message_id, Accept::keywords(words))
            .with_default(PromptInput::Keyword(now.to_owned())),
    )
}

fn adjust_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(objects) = selection_answer(state, "objects") else {
        let accept = Accept::Selection {
            min: 1,
            max: None,
            types: vec![IMAGE.to_owned()],
        };
        return Ok(Step::Ask(Prompt::new(
            "objects",
            OBJECTS.message_id,
            accept,
        )));
    };
    let first = objects.first().and_then(|id| id.parse().ok());
    let now = first.and_then(|id| placed(state.snapshot, id).ok());
    let now = now.map(|image| image.adjust).unwrap_or_default();
    for (key, message, value) in [
        ("brightness", BRIGHTNESS, now.brightness),
        ("contrast", CONTRAST, now.contrast),
        ("fade", FADE, now.fade),
    ] {
        if number_answer(state, key).is_none() {
            let accept = Accept::Number {
                dimension: arc_base::Dimension::NONE,
                min: Some(0.0),
                max: Some(100.0),
                integer: true,
            };
            let value = arc_base::Quantity::new(f64::from(value), arc_base::Dimension::NONE);
            return Ok(Step::Ask(
                Prompt::new(key, message.message_id, accept)
                    .with_default(PromptInput::Number(value)),
            ));
        }
    }
    let Some(transparent) = keyword_answer(state, "transparent") else {
        return Ok(on_off("transparent", TRANSPARENT, now.transparent));
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the prompt takes whole numbers from 0 to 100"
    )]
    let number = |key| number_answer(state, key).map(|v| v as u8);
    done(serde_json::json!({
        "objects": objects, "brightness": number("brightness"), "contrast": number("contrast"),
        "fade": number("fade"), "transparent": transparent == "on",
    }))
}

fn frame_next(state: &PromptState<'_>) -> Result<Step> {
    match keyword_answer(state, "shown") {
        Some(shown) => done(serde_json::json!({"shown": shown == "on"})),
        None => Ok(on_off("shown", SHOWN, framed(state.snapshot))),
    }
}

/// Registers the commands of the area and applies their names.
///
/// # Errors
///
/// `cmd.duplicate` when an identifier is already registered, and the errors of [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        spec(ATTACH, ATTACH_LABEL, ATTACH_DESCRIPTION, attach)
            .with_permissions([Permission::Edit, Permission::FileRead])
            .with_prompt(machine(attach_next, check_place)),
    )?;
    registry.register(
        spec(
            "draftbuilder.image.clip",
            CLIP_LABEL,
            CLIP_DESCRIPTION,
            clip,
        )
        .with_prompt(machine(clip_next, accept_all)),
    )?;
    registry.register(
        spec(
            "draftbuilder.image.adjust",
            ADJUST_LABEL,
            ADJUST_DESCRIPTION,
            adjust,
        )
        .with_prompt(machine(adjust_next, accept_all)),
    )?;
    registry.register(
        spec(
            "draftbuilder.image.frame",
            FRAME_LABEL,
            FRAME_DESCRIPTION,
            frame,
        )
        .with_prompt(machine(frame_next, accept_all)),
    )?;
    register_names(registry, Area::Image)
}
