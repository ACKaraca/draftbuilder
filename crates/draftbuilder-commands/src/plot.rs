//! PLOT (`draftbuilder.plot.file`, area `plot`): writes a layout, or the model space on an ISO paper
//! size at a scale or fitted to the page, as one page of a PDF or SVG file or as a PNG or TIFF image;
//! or several layouts, each on a page of its own, as one PDF file.
//!
//! The page and the writers are the foundation's (`arc-draft`, `arc-io-pdf`). The rows of the
//! capability document, with what the command supports, are in `docs/architecture/overview.md`.

use std::path::Path;

use arc_base::math::Point2;
use arc_base::{Dimension, Error, Result};
use arc_command::{
    Accept, CommandSpec, Context, Permission, PointDims, Prompt, PromptInput, PromptState,
    Registry, Step, UndoBehavior,
};
use arc_doc::Snapshot;
use arc_draft::display::{DisplayOptions, Lists};
use arc_draft::plot::{
    Paper as Page, PlotArea, PlotOptions, PlotScale, PlotStream, layout_stream_with_links,
    model_stream_with_links,
};
use arc_draft::raster::{Raster, RasterOptions, render};
use arc_io_dxf::loss::{Direction, LossHeader, LossReport, LossSummary};
use arc_io_pdf::{MAX_LAYOUTS, OutlineEntry, WriteOptions, write_pdf, write_svg};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{done, keyword_of, machine, option, point_of};
use crate::error::{Message, codes};
use crate::page_setup::{OPTION_NONE, STYLE_TABLE};
use crate::plot_style::stored_name;
use crate::save::write_atomic;
use crate::text::{check_finite, invalid, text};
use crate::vocabulary::{Area, register_names};

/// The blank margin at every edge of the page, in millimeters.
pub(crate) const MARGIN_MM: f64 = 10.0;

/// The most pixels of an image: an A0 page at 300 dots per inch has 139 million.
const MAX_PIXELS: u64 = 150_000_000;

/// An ISO 216 paper size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    /// 210 by 297 mm.
    #[default]
    A4,
    /// 297 by 420 mm.
    A3,
    /// 420 by 594 mm.
    A2,
    /// 594 by 841 mm.
    A1,
    /// 841 by 1189 mm.
    A0,
}

impl Paper {
    /// The short and the long side in millimeters.
    pub(crate) fn sides(self) -> (f64, f64) {
        match self {
            Self::A4 => (210.0, 297.0),
            Self::A3 => (297.0, 420.0),
            Self::A2 => (420.0, 594.0),
            Self::A1 => (594.0, 841.0),
            Self::A0 => (841.0, 1189.0),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::A3 => "A3",
            Self::A2 => "A2",
            Self::A1 => "A1",
            Self::A0 => "A0",
        }
    }
}

/// Which way the page lies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// The long side across.
    #[default]
    Landscape,
    /// The short side across.
    Portrait,
}

/// Parameters of `draftbuilder.plot.file`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlotParams {
    /// The file to write, inside the session's write roots; its extension, `.pdf`, `.svg`, `.png`,
    /// `.tif` or `.tiff`, is the format.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The name of the layout to plot, with its own paper, margins and scale; the settings below are for
    /// the model space, which is plotted when this is absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub layout: Option<String>,
    /// The names of the layouts to plot in this order, each on a page of its own with a bookmark, in
    /// place of `layout`; more than one needs a PDF file.
    #[serde(default)]
    #[schemars(length(max = 256), inner(length(min = 1, max = 255)))]
    pub layouts: Vec<String>,
    /// Two opposite corners of the plotted area; everything drawn when absent.
    #[serde(default)]
    pub window: Option<[[f64; 2]; 2]>,
    /// The paper size; A4 when absent.
    #[serde(default)]
    pub paper: Option<Paper>,
    /// The orientation; landscape when absent.
    #[serde(default)]
    pub orientation: Option<Orientation>,
    /// The drawing length one paper length stands for, both in one unit: 100 is 1:100. Fitted to the
    /// page when absent. A drawing without a unit counts in millimeters.
    #[serde(default)]
    pub scale: Option<f64>,
    /// The name of the plot style table of the drawing that sets the pens; the objects' own colors and
    /// lineweights when absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub style_table: Option<String>,
    /// The pixels per inch of an image, 1 to 10000; 300 when absent. Only for PNG and TIFF.
    #[serde(default)]
    pub dpi: Option<f64>,
}

/// Parameters of `draftbuilder.plot.preview`: the page of `draftbuilder.plot.file`. Without any of them, the
/// current space.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {
    /// The name of the layout to show; the settings below are for the model space.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub layout: Option<String>,
    /// The paper size; A4 when absent.
    #[serde(default)]
    pub paper: Option<Paper>,
    /// The orientation; landscape when absent.
    #[serde(default)]
    pub orientation: Option<Orientation>,
    /// The drawing length one paper length stands for: 100 is 1:100. Fitted to the page when absent.
    #[serde(default)]
    pub scale: Option<f64>,
}

/// The result of `draftbuilder.plot.preview`: what a plot of the page is.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PreviewResult {
    /// The layout, absent for the model space.
    pub layout: Option<String>,
    /// The width and height of the page in millimeters.
    pub page: [f64; 2],
    /// Whether the area at the scale asked for is larger than the page, so its edges are missing.
    pub cropped: bool,
    /// Whether the page names a plot style table that the drawing does not have.
    pub style_table_missing: bool,
}

/// The result of `draftbuilder.plot.file`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlotResult {
    /// The file written.
    pub path: String,
    /// The width and height of the first page in millimeters.
    pub page: [f64; 2],
    /// The number of pages.
    pub pages: usize,
    /// Whether the area at the scale asked for is larger than the page, so its edges are missing.
    pub cropped: bool,
    /// What the file does not hold as drawn, in the form of the foundation's loss reports.
    pub report: serde_json::Value,
    /// Problems that did not stop the plot.
    pub warnings: Vec<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-plot-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-plot-description",
};
const AREA: Message = Message {
    message_id: "db-cmd-plot-area",
};
const CORNER: Message = Message {
    message_id: "db-cmd-plot-corner",
};
const OTHER_CORNER: Message = Message {
    message_id: "db-cmd-plot-other-corner",
};
const PAPER: Message = Message {
    message_id: "db-cmd-plot-paper",
};
const ORIENTATION: Message = Message {
    message_id: "db-cmd-plot-orientation",
};
const SCALE: Message = Message {
    message_id: "db-cmd-plot-scale",
};
/// The identifier of the command PLOT runs.
pub const PLOT: &str = "draftbuilder.plot.file";
/// The identifier of the command PREVIEW runs. The window shows its preview panel after it.
pub const PREVIEW: &str = "draftbuilder.plot.preview";
const PREVIEW_LABEL: Message = Message {
    message_id: "db-cmd-plot-preview-label",
};
const PREVIEW_DESCRIPTION: Message = Message {
    message_id: "db-cmd-plot-preview-description",
};
const PATH: Message = Message {
    message_id: "db-cmd-plot-path",
};
pub(crate) const OPTION_ALL: Message = Message {
    message_id: "db-cmd-plot-option-all",
};
pub(crate) const OPTION_WINDOW: Message = Message {
    message_id: "db-cmd-plot-option-window",
};
const OPTION_LAYOUT: Message = Message {
    message_id: "db-cmd-plot-option-layout",
};
const OPTION_LAYOUTS: Message = Message {
    message_id: "db-cmd-plot-option-layouts",
};
const OPTION_LANDSCAPE: Message = Message {
    message_id: "db-cmd-plot-option-landscape",
};
const OPTION_PORTRAIT: Message = Message {
    message_id: "db-cmd-plot-option-portrait",
};
pub(crate) const OPTION_FIT: Message = Message {
    message_id: "db-cmd-plot-option-fit",
};
/// The papers in the order the prompt lists them.
pub(crate) const PAPERS: [(&str, Message); 5] = [
    (
        "a4",
        Message {
            message_id: "db-cmd-plot-option-a4",
        },
    ),
    (
        "a3",
        Message {
            message_id: "db-cmd-plot-option-a3",
        },
    ),
    (
        "a2",
        Message {
            message_id: "db-cmd-plot-option-a2",
        },
    ),
    (
        "a1",
        Message {
            message_id: "db-cmd-plot-option-a1",
        },
    ),
    (
        "a0",
        Message {
            message_id: "db-cmd-plot-option-a0",
        },
    ),
];
/// The orientations in the order the prompt lists them.
pub(crate) const ORIENTATIONS: [(&str, Message); 2] = [
    ("landscape", OPTION_LANDSCAPE),
    ("portrait", OPTION_PORTRAIT),
];

/// The format of a plot file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Pdf,
    Svg,
    Png,
    Tiff,
}

/// The format the extension of the file names.
fn format_of(path: &str) -> Result<Format> {
    let extension = Path::new(path).extension().and_then(|e| e.to_str());
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("pdf") => Ok(Format::Pdf),
        Some("svg") => Ok(Format::Svg),
        Some("png") => Ok(Format::Png),
        Some("tif" | "tiff") => Ok(Format::Tiff),
        _ => Err(Error::new(codes::PLOT_FORMAT_UNKNOWN)),
    }
}

/// The lower left and the upper right corner of the rectangle between two opposite corners.
pub(crate) fn window(field: &str, [a, b]: [[f64; 2]; 2]) -> Result<[Point2; 2]> {
    check_finite(field, &[a[0], a[1], b[0], b[1]])?;
    if a[0] == b[0] || a[1] == b[1] {
        return Err(invalid(field));
    }
    Ok([
        Point2::new(a[0].min(b[0]), a[1].min(b[1])),
        Point2::new(a[0].max(b[0]), a[1].max(b[1])),
    ])
}

/// The page of the model space, and whether the area at the scale asked for is larger than the page.
fn model_page(snapshot: &Snapshot, p: &PlotParams) -> Result<(PlotStream, bool)> {
    let space = crate::model_space(snapshot).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let (short, long) = p.paper.unwrap_or_default().sides();
    let (width, height) = match p.orientation.unwrap_or_default() {
        Orientation::Landscape => (long, short),
        Orientation::Portrait => (short, long),
    };
    let page = Page {
        width,
        height,
        margins: [MARGIN_MM; 4],
    };
    // The other defaults are what a plot of a drawing needs: centered, lineweights on, white paper.
    let options = PlotOptions {
        area: match p.window {
            Some(corners) => {
                let [min, max] = window("window", corners)?;
                PlotArea::Window { min, max }
            }
            None => PlotArea::Extents,
        },
        scale: match p.scale {
            Some(n) if n.is_finite() && n > 0.0 => PlotScale::Ratio(n.recip()),
            Some(_) => return Err(invalid("scale")),
            None => PlotScale::Fit,
        },
        style_table: p
            .style_table
            .as_deref()
            .map(|name| stored_name(snapshot, name))
            .transpose()?,
        ..PlotOptions::default()
    };
    let display = DisplayOptions {
        annotation_scale: crate::annotation::shown(snapshot, Some(space)),
        ..DisplayOptions::default()
    };
    let links = crate::links::of(snapshot);
    let links = links.as_ref();
    let mut stream = model_stream_with_links(
        snapshot,
        Lists::Direct,
        links,
        space,
        &page,
        &options,
        &display,
    )?
    .stream;
    load_images(snapshot, &mut stream);
    // The area is centered, so one that is too large is cut to the full printable side.
    let [low, high] = stream.area;
    let cropped = p.scale.is_some()
        && (high.x - low.x >= width - 2.0 * MARGIN_MM
            || high.y - low.y >= height - 2.0 * MARGIN_MM);
    Ok((stream, cropped))
}

/// The page a plot with these settings makes.
fn preview_page(snapshot: &Snapshot, p: &PreviewParams) -> Result<(PlotStream, PreviewResult)> {
    let model = p.paper.is_some() || p.orientation.is_some() || p.scale.is_some();
    let layout = match &p.layout {
        None if !model => crate::layout::current_name(snapshot),
        named => named.clone(),
    };
    let params = PlotParams {
        path: String::new(),
        layout: None,
        layouts: Vec::new(),
        window: None,
        paper: p.paper,
        orientation: p.orientation,
        scale: p.scale,
        style_table: None,
        dpi: None,
    };
    let (stream, cropped, style_table_missing) = match &layout {
        Some(name) => {
            let (stream, missing) = layout_page(snapshot, name, &params)?;
            (stream, false, missing)
        }
        None => {
            let (stream, cropped) = model_page(snapshot, &params)?;
            (stream, cropped, false)
        }
    };
    let result = PreviewResult {
        layout,
        page: [stream.width, stream.height],
        cropped,
        style_table_missing,
    };
    Ok((stream, result))
}

/// An image of the page a plot with these settings makes, at most `side` pixels wide and high.
///
/// # Errors
///
/// As `draftbuilder.plot.file`.
pub fn preview(
    snapshot: &Snapshot,
    p: &PreviewParams,
    side: u32,
) -> Result<(Raster, PreviewResult)> {
    let (stream, result) = preview_page(snapshot, p)?;
    let inches = stream.width.max(stream.height) / 25.4;
    let options = RasterOptions {
        // The renderer takes 1 to 10000 pixels per inch.
        dpi: (f64::from(side.saturating_sub(1)) / inches).clamp(1.0, 10_000.0),
        max_pixels: MAX_PIXELS,
    };
    Ok((render(&stream, &options)?, result))
}

fn load_images(snapshot: &Snapshot, stream: &mut PlotStream) {
    if let Some(images) = crate::image::of(snapshot) {
        stream.load_images(&*images.0);
    }
}

/// The page of the layout named `name`, as its settings say, and whether the plot style table they name is
/// missing, as in a drawing from a file.
fn layout_page(snapshot: &Snapshot, name: &str, p: &PlotParams) -> Result<(PlotStream, bool)> {
    let given = [
        ("window", p.window.is_some()),
        ("paper", p.paper.is_some()),
        ("orientation", p.orientation.is_some()),
        ("scale", p.scale.is_some()),
        ("style_table", p.style_table.is_some()),
    ];
    if let Some((field, _)) = given.iter().find(|(_, given)| *given) {
        return Err(invalid(field));
    }
    let layout = crate::layout::named(snapshot, name)?;
    let options = PlotOptions::from_layout(snapshot, layout)?;
    let display = DisplayOptions::default();
    let missing = options
        .style_table
        .as_deref()
        .is_some_and(|name| stored_name(snapshot, name).ok().as_deref() != Some(name));
    let links = crate::links::of(snapshot);
    let links = links.as_ref();
    let mut stream =
        layout_stream_with_links(snapshot, Lists::Direct, links, layout, &options, &display)?
            .stream;
    load_images(snapshot, &mut stream);
    Ok((stream, missing))
}

/// The image of a page and the report of what it does not show.
fn image(stream: &PlotStream, format: Format, dpi: Option<f64>) -> Result<(Vec<u8>, LossReport)> {
    let options = RasterOptions {
        dpi: dpi.unwrap_or(RasterOptions::default().dpi),
        max_pixels: MAX_PIXELS,
    };
    let raster = render(stream, &options)?;
    let (name, bytes) = match format {
        Format::Tiff => ("tiff", raster.tiff()?),
        _ => ("png", raster.png()?),
    };
    let mut report = LossReport {
        header: LossHeader::new(name, "", Direction::Export, None),
        summary: LossSummary::default(),
        items: Vec::new(),
        truncated: false,
    };
    draftbuilder_io::report::note(
        &mut report,
        draftbuilder_io::error::IMAGE_ITEM_LEFT_OUT,
        "IMAGE",
        u64::try_from(raster.skipped).unwrap_or(u64::MAX),
    );
    Ok((bytes, report))
}

/// A bookmark for each page of several layouts, without the control characters a name from a file may hold.
fn bookmarks(names: &[&String]) -> Vec<OutlineEntry> {
    if names.len() < 2 {
        return Vec::new();
    }
    let title = |name: &str| name.chars().filter(|c| !c.is_control()).collect::<String>();
    let titles = names.iter().map(|name| title(name)).zip(0..);
    titles
        .filter(|(title, _)| !title.trim().is_empty())
        .map(|(title, page)| OutlineEntry::new(title, page))
        .collect()
}

fn run(ctx: &mut Context<'_>, p: PlotParams) -> Result<PlotResult> {
    let format = format_of(&p.path)?;
    if p.dpi.is_some() && matches!(format, Format::Pdf | Format::Svg) {
        return Err(invalid("dpi"));
    }
    if p.layouts.len() > MAX_LAYOUTS
        || (p.layout.is_some() && !p.layouts.is_empty())
        || (p.layouts.len() > 1 && format != Format::Pdf)
    {
        return Err(invalid("layouts"));
    }
    let names: Vec<&String> = p.layout.iter().chain(&p.layouts).collect();
    let mut streams = Vec::with_capacity(names.len().max(1));
    let mut cropped = false;
    let mut missing_tables = 0;
    for name in &names {
        let (stream, missing) = layout_page(ctx.snapshot(), name, &p)?;
        streams.push(stream);
        missing_tables += u64::from(missing);
        ctx.checkpoint()?;
    }
    if names.is_empty() {
        let (stream, cut) = model_page(ctx.snapshot(), &p)?;
        streams.push(stream);
        cropped = cut;
    }
    ctx.checkpoint()?;
    let mut write = WriteOptions {
        limits: *ctx.limits(),
        outline: bookmarks(&names),
        ..WriteOptions::default()
    };
    let pages: Vec<&PlotStream> = streams.iter().collect();
    let first = streams.first().ok_or_else(|| invalid("layouts"))?;
    let (bytes, mut report) = match format {
        Format::Pdf => write_pdf(&pages, &mut write).map(|o| (o.bytes, o.report))?,
        Format::Svg => write_svg(first, &mut write).map(|o| (o.bytes, o.report))?,
        Format::Png | Format::Tiff => image(first, format, p.dpi)?,
    };
    ctx.checkpoint()?;
    let warnings = write_atomic(ctx.session(), Path::new(&p.path), &bytes)?;
    if let Some(name) = names.last() {
        crate::layout::remember(ctx, name);
    }
    report.header.file_name = Some(p.path.clone());
    draftbuilder_io::report::note(
        &mut report,
        draftbuilder_io::error::PLOT_STYLE_TABLE_MISSING,
        "PLOT_STYLE_TABLE",
        missing_tables,
    );
    Ok(PlotResult {
        path: p.path,
        page: [first.width, first.height],
        pages: streams.len(),
        cropped,
        report: serde_json::to_value(&report)
            .map_err(|_| Error::new(arc_command::error::codes::RESULT_INVALID))?,
        warnings,
    })
}

/// The prompt for a corner of an area of the current space.
pub(crate) fn corner_prompt(other: bool) -> Step {
    let (key, message) = if other {
        ("other_corner", OTHER_CORNER)
    } else {
        ("corner", CORNER)
    };
    let accept = Accept::Point {
        dims: PointDims::Two,
    };
    Step::Ask(Prompt::new(key, message.message_id, accept))
}

pub(crate) fn paper_prompt() -> Step {
    let words = PAPERS.map(|(id, label)| option(id, label, None));
    Step::Ask(
        Prompt::new("paper", PAPER.message_id, Accept::keywords(words))
            .with_default(PromptInput::Keyword("a4".to_owned())),
    )
}

pub(crate) fn orientation_prompt() -> Step {
    let words = ORIENTATIONS.map(|(id, label)| option(id, label, id.chars().next()));
    let accept = Accept::keywords(words);
    Step::Ask(
        Prompt::new("orientation", ORIENTATION.message_id, accept)
            .with_default(PromptInput::Keyword("landscape".to_owned())),
    )
}

fn path_prompt() -> Step {
    Step::Ask(Prompt::new("path", PATH.message_id, text(1)))
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let word = |key| state.answer(key).and_then(keyword_of);
    let corner = |key| state.answer(key).and_then(|input| point_of(state, input));
    let area = match word("area") {
        None => {
            // On a layout the pointer has no corners of the model space to give.
            let on_layout = crate::layout::current(state.snapshot).is_some();
            let mut words = vec![option("all", OPTION_ALL, Some('a'))];
            if !on_layout {
                words.push(option("window", OPTION_WINDOW, Some('w')));
            }
            if crate::layout::any(state.snapshot) {
                words.push(option("layout", OPTION_LAYOUT, Some('l')));
                words.push(option("layouts", OPTION_LAYOUTS, Some('e')));
            }
            let default = if on_layout { "layout" } else { "all" };
            return Ok(Step::Ask(
                Prompt::new("area", AREA.message_id, Accept::keywords(words))
                    .with_default(PromptInput::Keyword(default.to_owned())),
            ));
        }
        Some("layout") => {
            let Some(PromptInput::Text(layout)) = state.answer("layout") else {
                return Ok(Step::Ask(crate::layout::name_prompt(state)));
            };
            return match state.answer("path") {
                Some(PromptInput::Text(path)) => {
                    done(serde_json::json!({"path": path, "layout": layout}))
                }
                _ => Ok(path_prompt()),
            };
        }
        Some("layouts") => {
            return match state.answer("path") {
                Some(PromptInput::Text(path)) => {
                    let layouts = crate::layout::names(state.snapshot);
                    done(serde_json::json!({"path": path, "layouts": layouts}))
                }
                _ => Ok(path_prompt()),
            };
        }
        Some("window") => match (corner("corner"), corner("other_corner")) {
            (None, _) => return Ok(corner_prompt(false)),
            (_, None) => return Ok(corner_prompt(true)),
            (Some(a), Some(b)) => Some([[a.x, a.y], [b.x, b.y]]),
        },
        Some(_) => None,
    };
    let Some(paper) = word("paper") else {
        return Ok(paper_prompt());
    };
    let Some(orientation) = word("orientation") else {
        return Ok(orientation_prompt());
    };
    let scale = match state.answer("scale") {
        Some(PromptInput::Number(n)) => Some(n.value()),
        Some(_) => None,
        None => {
            return Ok(Step::Ask(
                Prompt::new("scale", SCALE.message_id, Accept::number(Dimension::NONE))
                    .or(Accept::keywords([option("fit", OPTION_FIT, Some('f'))]))
                    .with_default(PromptInput::Keyword("fit".to_owned())),
            ));
        }
    };
    let table = match state.answer("style_table") {
        Some(PromptInput::Text(name)) => Some(name),
        None if crate::plot_style::count(state.snapshot) > 0 => {
            return Ok(Step::Ask(
                Prompt::new("style_table", STYLE_TABLE.message_id, text(1))
                    .or(Accept::keywords([option("none", OPTION_NONE, None)]))
                    .with_default(PromptInput::Keyword("none".to_owned())),
            ));
        }
        _ => None,
    };
    match state.answer("path") {
        Some(PromptInput::Text(path)) => done(serde_json::json!({
            "path": path, "window": area, "paper": paper, "orientation": orientation,
            "scale": scale, "style_table": table
        })),
        _ => Ok(path_prompt()),
    }
}

pub(crate) fn check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("other_corner", input) => {
            let first = state.answer("corner").and_then(|i| point_of(state, i));
            match (first, point_of(state, input)) {
                (Some(a), Some(b)) => window("window", [[a.x, a.y], [b.x, b.y]]).map(|_| ()),
                _ => Ok(()),
            }
        }
        ("scale", PromptInput::Number(n)) if n.value() <= 0.0 => Err(invalid("scale")),
        ("layout", PromptInput::Text(name)) => {
            crate::layout::named(state.snapshot, name).map(|_| ())
        }
        ("style_table", PromptInput::Text(name)) => stored_name(state.snapshot, name).map(|_| ()),
        ("path", PromptInput::Text(path)) => format_of(path).map(|_| ()),
        _ => Ok(()),
    }
}

/// Registers the commands of the area and applies their names.
///
/// # Errors
///
/// `cmd.duplicate` when the identifier is already registered, and the errors of
/// [`register_names`].
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        CommandSpec::new(PLOT, LABEL.message_id, DESCRIPTION.message_id, run)
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read, Permission::FileWrite])
            .with_prompt(machine(next, check)),
    )?;
    registry.register(
        CommandSpec::new(
            PREVIEW,
            PREVIEW_LABEL.message_id,
            PREVIEW_DESCRIPTION.message_id,
            |ctx: &mut Context<'_>, p: PreviewParams| {
                preview_page(ctx.snapshot(), &p).map(|(_, result)| result)
            },
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read]),
    )?;
    for command in crate::layout::specs() {
        registry.register(command)?;
    }
    registry.register(crate::page_setup::command())?;
    registry.register(crate::plot_style::command())?;
    registry.register(crate::annotation::command())?;
    register_names(registry, Area::Plot)
}
