//! What the viewport draws of a drawing: the objects of the current space. A layout is drawn as a
//! sheet: the edge of its paper, the outline of its margins, its entities, and each viewport with its
//! frame and what it shows of the model space.
//!
//! The paper has the background color of the viewport, so the colors of a drawing, which the shell adapts to
//! that background, stay readable on it.

use std::sync::{Mutex, PoisonError};

use arc_base::math::{Point2, Point3};
use arc_base::{Color, ObjectId, Result};
use arc_doc::link::Links;
use arc_doc::{Object, Snapshot};
use arc_draft::display::{Lists, viewport_list_with_links};
use arc_draft::image::Images;
use arc_draft::layout::{LAYOUT, VIEWPORT, settings, sheet_size};
use arc_draft::types::{ENTITIES, SpaceUnit, f64_at};
use arc_geom::{Curve2, Polyline2, PolylineVertex};
use arc_gpu::draft::{
    DraftOptions, MARGIN_COLOR, PAINT_BACKGROUND, PAINT_PAPER, Widths, display_options,
    extract_entity_with_links, extract_primitives_tolerant,
};
use arc_gpu::{CurveItem, CurvePath, Extraction, LineStyle, LineWidth, RenderItem};
use draftbuilder_commands::{annotation, current_space, image, links, settings::space_unit};

/// The color of the edge of the paper, lighter than the margins on a dark background.
const EDGE_COLOR: Color = Color::new(0.8, 0.8, 0.8, 1.0);

/// The object types the window draws: the entities, the sheets and the viewports.
pub fn types() -> impl Iterator<Item = &'static str> {
    ENTITIES.iter().copied().chain([LAYOUT, VIEWPORT])
}

/// The current space, the annotation scale it shows and the loaded drawings the snapshot refers to, and the source of its
/// images.
type Shown = (Option<ObjectId>, f64, Option<Links>, Option<Images>);

/// The extractor of the window: the drawing of one object in the current space.
#[derive(Debug, Default)]
pub struct Drawing {
    options: DraftOptions,
    /// The current space of the snapshot drawn last and the annotation scale it shows. Looking them up reads the rows of the document, too
    /// much to do for every object.
    space: Mutex<Option<(Snapshot, Shown)>>,
}

impl Drawing {
    fn shown(&self, snapshot: &Snapshot) -> Shown {
        let mut kept = self.space.lock().unwrap_or_else(PoisonError::into_inner);
        match &*kept {
            Some((of, shown)) if of.ptr_eq(snapshot) => shown.clone(),
            _ => {
                let space = current_space(snapshot);
                let shown = (
                    space,
                    annotation::shown(snapshot, space),
                    links::of(snapshot),
                    image::of(snapshot),
                );
                *kept = Some((snapshot.clone(), shown.clone()));
                shown
            }
        }
    }

    /// The drawing of `object`; empty for an object that does not belong to the current space.
    ///
    /// # Errors
    ///
    /// The errors of [`extract_entity_with_links`] and [`extract_primitives_tolerant`].
    pub fn extract(&self, snapshot: &Snapshot, object: &Object) -> Result<Extraction> {
        let (space, scale, links, images) = self.shown(snapshot);
        if space.is_none() || object.header.owner != space {
            return Ok(Extraction::default());
        }
        let mut options = self.options.clone();
        options.images = images;
        let key = snapshot
            .type_key(snapshot.resolve(object.id)?)
            .map(|key| key.as_str());
        let mut out = match key {
            Some(LAYOUT) => return sheet(object),
            Some(VIEWPORT) => viewport(snapshot, links.as_ref(), object.id, &options)?,
            _ => {
                options.display.annotation_scale = scale;
                extract_entity_with_links(snapshot, links.as_ref(), object.id, &options)?.extraction
            }
        };
        on_screen(
            &mut out,
            SpaceUnit::Millimeter.factor_to(space_unit(snapshot, space)),
        );
        Ok(out)
    }
}

fn viewport(
    snapshot: &Snapshot,
    links: Option<&Links>,
    id: ObjectId,
    options: &DraftOptions,
) -> Result<Extraction> {
    let display = display_options(options);
    // A viewport whose list fails is left out, as in a plot of the sheet.
    let Ok(list) = viewport_list_with_links(snapshot, Lists::Direct, links, id, &display) else {
        return Ok(Extraction::default());
    };
    let clip = list.clip.as_ref();
    let mut out = extract_primitives_tolerant(
        snapshot,
        &list.primitives,
        Widths::Paper,
        PAINT_BACKGROUND,
        clip,
        options,
    )?
    .extraction;
    if let Some(frame) = clip {
        out.items.push(outline(frame.clone(), MARGIN_COLOR));
    }
    Ok(out)
}

/// Fits what is made for white paper in millimeters to the window: masks take the background color and
/// lineweights the size of a millimeter in the unit of the space.
fn on_screen(out: &mut Extraction, millimeter: f64) {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a ratio of two length units"
    )]
    let millimeter = millimeter as f32;
    for item in &mut out.items {
        match item {
            RenderItem::Mesh(mesh) => {
                for instance in &mut mesh.instances {
                    if instance.flags & PAINT_PAPER != 0 {
                        instance.flags = instance.flags & !PAINT_PAPER | PAINT_BACKGROUND;
                    }
                }
            }
            RenderItem::Curves(CurveItem { style, .. }) => {
                if let LineWidth::Paper(width) = &mut style.width {
                    *width *= millimeter;
                }
            }
            RenderItem::Lines(_) | RenderItem::Image(_) => {}
        }
    }
}

/// The edge of the paper and the outline of the printable area.
fn sheet(layout: &Object) -> Result<Extraction> {
    let values = &layout.values;
    let (width, height) = sheet_size(values);
    let margin = |index| f64_at(values, index).unwrap_or(0.0);
    let low = Point2::new(
        margin(settings::MARGIN_LEFT),
        margin(settings::MARGIN_BOTTOM),
    );
    let high = Point2::new(
        width - margin(settings::MARGIN_RIGHT),
        height - margin(settings::MARGIN_TOP),
    );
    let mut out = Extraction::default();
    let paper = rectangle(Point2::origin(), Point2::new(width, height))?;
    out.items.push(outline(paper, EDGE_COLOR));
    if low.x < high.x && low.y < high.y {
        out.items.push(outline(rectangle(low, high)?, MARGIN_COLOR));
    }
    Ok(out)
}

fn rectangle(low: Point2, high: Point2) -> Result<Polyline2> {
    let corner = |x, y| PolylineVertex::new(Point2::new(x, y), 0.0);
    let corners = [
        corner(low.x, low.y),
        corner(high.x, low.y),
        corner(high.x, high.y),
        corner(low.x, high.y),
    ];
    Polyline2::new(corners.into(), true)
}

fn outline(boundary: Polyline2, color: Color) -> RenderItem {
    RenderItem::Curves(CurveItem {
        origin: Point3::origin(),
        paths: vec![CurvePath::curve(Curve2::Polyline(boundary))],
        style: LineStyle::round(LineWidth::Screen(1.0)),
        color,
        pattern: None,
        clip: None,
    })
}
