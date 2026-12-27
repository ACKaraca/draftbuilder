//! PUBLISH (`draftbuilder.plot.publish`): the sheets of several drawings in one PDF file (DB-PLOT-035).
//!
//! The drawings are read from their files, as they were saved; the open drawing is not touched. A folder
//! stands for its drawings in the order of their names, in which numbers count as numbers. Beside a DXF
//! file, a DWG file with the same name is left out: the DXF file is what a DWG drawing is saved as. A sheet
//! set stands for its sheets.
//!
//! A drawing gives its layouts that hold something, or its model space when none does. A drawing that
//! cannot be read or drawn does not stop the others: the result names it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use arc_base::{Error, Result};
use arc_command::{
    CommandSpec, Context, Permission, Prompt, PromptInput, PromptState, Registry, Step,
    UndoBehavior,
};
use arc_doc::Snapshot;
use arc_doc::link;
use arc_draft::layout::VIEWPORT;
use arc_draft::plot::PlotStream;
use arc_io_pdf::{MAX_LAYOUTS, WriteOptions, write_pdf};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{accept_all, done, machine};
use crate::error::{Message, codes};
use crate::open::{Format, detect, open_drawing};
use crate::plot::{PlotParams, bookmarks, layout_page, model_page};
use crate::save::{check_target_writable, write_atomic};
use crate::scratch::scratch;
use crate::select::candidates::entities_of;
use crate::text::text;
use crate::{layout, links, script, sheet_set};

/// The identifier of the command PUBLISH runs.
pub const PUBLISH: &str = "draftbuilder.plot.publish";

/// The most drawings of one file.
const MAX_DRAWINGS: usize = 1000;

/// What to print of a drawing, or of each drawing in a folder.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sheets {
    /// A DWG or DXF file, a folder of them, or a sheet set (`.arcsheets`), inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub drawing: String,
    /// The names of the layouts, in this order. Without any, every layout that holds something, or the model
    /// space when none does. A sheet set names its own.
    #[serde(default)]
    #[schemars(length(max = 256), inner(length(min = 1, max = 255)))]
    pub layouts: Vec<String>,
    /// The subset of a sheet set, with the ones in it; the whole set when absent.
    #[serde(default)]
    #[schemars(length(max = 1024))]
    pub subset: Option<String>,
}

/// What is asked of a drawing.
enum Spaces {
    /// The layouts that hold something, or the model space.
    Filled,
    /// These layouts.
    Named(Vec<String>),
    /// The sheet of a set: its layout, or the model space, and its name.
    Sheet(Option<String>, String),
}

impl Spaces {
    fn of(layouts: Vec<String>) -> Self {
        if layouts.is_empty() {
            Self::Filled
        } else {
            Self::Named(layouts)
        }
    }

    /// The layouts of the drawing `snapshot`; none for its model space.
    fn names(&self, snapshot: &Snapshot) -> Vec<String> {
        match self {
            Self::Filled => filled(snapshot),
            Self::Named(names) => names.clone(),
            Self::Sheet(layout, _) => layout.iter().cloned().collect(),
        }
    }
}

/// Parameters of `draftbuilder.plot.publish`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishParams {
    /// The PDF file to write, inside the session's write roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The drawings, in the order of their pages.
    #[schemars(length(min = 1, max = 1000))]
    pub sheets: Vec<Sheets>,
}

/// A page of the file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PublishedSheet {
    /// The drawing file.
    pub drawing: String,
    /// The layout; null for the model space.
    pub layout: Option<String>,
}

/// A drawing or a layout that is not in the file.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FailedSheet {
    /// The drawing file.
    pub drawing: String,
    /// The layout; null when it is the whole drawing.
    pub layout: Option<String>,
    /// The code of the error.
    pub code: String,
}

/// The result of `draftbuilder.plot.publish`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PublishResult {
    /// The file written.
    pub path: String,
    /// The pages, in order.
    pub sheets: Vec<PublishedSheet>,
    /// What could not be printed.
    pub failed: Vec<FailedSheet>,
    /// The number of external references that are missing from the pages, as their files were not found or
    /// cannot be read.
    pub references_missing: usize,
    /// What the file does not hold as drawn, in the form of the foundation's loss reports.
    pub report: serde_json::Value,
    /// Problems that did not stop the command.
    pub warnings: Vec<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-publish-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-publish-description",
};
const DRAWINGS: Message = Message {
    message_id: "db-cmd-publish-drawings",
};
const PATH: Message = Message {
    message_id: "db-cmd-publish-path",
};
const PROGRESS: Message = Message {
    message_id: "db-cmd-publish-progress",
};

/// A name for the order of a folder: without regard to case, and with its numbers filled up, so that 2 is
/// before 10.
fn order(name: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in name.to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{digits:0>20}"));
            digits.clear();
        }
        out.push(c);
    }
    out
}

/// The drawings in `folder`, which must be in a read root.
fn drawings_in(ctx: &Context<'_>, folder: &Path) -> Result<Vec<PathBuf>> {
    let io = |e| Error::new(arc_command::error::codes::PATH_IO).with_source(e);
    let real = std::fs::canonicalize(folder).map_err(io)?;
    let roots = &ctx.session().roots;
    let mut allowed = roots.read_roots().iter().chain(roots.write_roots());
    if !allowed.any(|root| real.starts_with(root)) {
        return Err(Error::new(arc_command::error::codes::PATH_OUTSIDE_ROOTS));
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&real).map_err(io)? {
        ctx.checkpoint()?;
        let path = folder.join(entry.map_err(io)?.file_name());
        if Format::of_path(&path).is_ok() && path.is_file() {
            found.push(path);
        }
    }
    let stem = |path: &Path| path.file_stem().map(std::ffi::OsStr::to_ascii_lowercase);
    let is_dxf = |path: &Path| Format::of_path(path).is_ok_and(|f| f == Format::Dxf);
    let dxf: BTreeSet<_> = found
        .iter()
        .filter(|p| is_dxf(p))
        .map(|p| stem(p))
        .collect();
    found.retain(|path| is_dxf(path) || !dxf.contains(&stem(path)));
    found.sort_by_cached_key(|path| order(&path.file_name().unwrap_or_default().to_string_lossy()));
    Ok(found)
}

/// The drawings of `sheets` with the layouts that are asked for.
fn listed(ctx: &Context<'_>, sheets: Vec<Sheets>) -> Result<Vec<(PathBuf, Spaces)>> {
    let mut out = Vec::new();
    for item in sheets {
        let path = PathBuf::from(&item.drawing);
        if path.is_dir() {
            let found = drawings_in(ctx, &path)?;
            let spaces = || Spaces::of(item.layouts.clone());
            out.extend(found.into_iter().map(|p| (p, spaces())));
        } else if sheet_set::is_set(&path) {
            let pages = sheet_set::pages(&ctx.session().roots, &path, item.subset.as_deref())?;
            let sheet = |(path, layout, name)| (path, Spaces::Sheet(layout, name));
            out.extend(pages.into_iter().map(sheet));
        } else {
            out.push((path, Spaces::of(item.layouts)));
        }
        if out.len() > MAX_DRAWINGS {
            return Err(script::limit("publish_drawings", MAX_DRAWINGS));
        }
    }
    Ok(out)
}

/// Reads the drawing at `path` as a drawing of its own.
fn read(ctx: &Context<'_>, path: &Path) -> Result<Snapshot> {
    let file = path.to_owned();
    let (snapshot, ()) = scratch(ctx.session(), move |ctx| {
        let format = detect(ctx, &file)?;
        open_drawing(ctx, &file, format, None).map(drop)
    })?;
    Ok(snapshot)
}

/// The layouts of the drawing that hold something.
fn filled(snapshot: &Snapshot) -> Vec<String> {
    let mut names = layout::names(snapshot);
    names.retain(|name| {
        layout::named(snapshot, name).is_ok_and(|space| {
            !entities_of(snapshot, space).is_empty()
                || !layout::held(snapshot, &[VIEWPORT], space).is_empty()
        })
    });
    names
}

/// Drawings with a layout of each, or none for the model space.
pub(crate) type Layouts = Vec<(PathBuf, Option<String>)>;

/// The layouts of the drawings `asked`, with none for a model space, and what cannot be read.
pub(crate) fn layouts(
    ctx: &Context<'_>,
    asked: Vec<Sheets>,
) -> Result<(Layouts, Vec<FailedSheet>)> {
    let (mut found, mut failed) = (Vec::new(), Vec::new());
    for (path, spaces) in listed(ctx, asked)? {
        ctx.checkpoint()?;
        match read(ctx, &path) {
            Ok(snapshot) => {
                let names = spaces.names(&snapshot);
                if names.is_empty() {
                    found.push((path, None));
                    continue;
                }
                for name in names {
                    match layout::named(&snapshot, &name) {
                        Ok(_) => found.push((path.clone(), Some(name))),
                        Err(error) => failed.push(failure(&path, Some(name), &error)),
                    }
                }
            }
            Err(error) => failed.push(failure(&path, None, &error)),
        }
    }
    Ok((found, failed))
}

fn failure(drawing: &Path, layout: Option<String>, error: &Error) -> FailedSheet {
    FailedSheet {
        drawing: drawing.to_string_lossy().into_owned(),
        layout,
        code: error.code().to_owned(),
    }
}

/// The number of references of the drawing that should be shown and are not.
fn references_missing(snapshot: &Snapshot) -> usize {
    let all = links::all(snapshot).into_iter();
    all.filter(|id| {
        link::info(snapshot, *id).is_some_and(|info| {
            let (_, status) = links::status(snapshot, *id, &info);
            matches!(status, links::Status::NotFound | links::Status::Unreadable)
        })
    })
    .count()
}

/// The pages of the file and what is told about them.
#[derive(Default)]
struct Pages {
    streams: Vec<PlotStream>,
    titles: Vec<String>,
    sheets: Vec<PublishedSheet>,
    failed: Vec<FailedSheet>,
    /// The first error, for a file that would have no page.
    error: Option<Error>,
    references_missing: usize,
    tables_missing: u64,
}

impl Pages {
    fn fail(&mut self, drawing: &Path, layout: Option<String>, error: Error) {
        self.failed.push(failure(drawing, layout, &error));
        self.error.get_or_insert(error);
    }

    fn add(&mut self, drawing: &Path, layout: Option<String>, spaces: &Spaces, stream: PlotStream) {
        let name = drawing.file_stem().unwrap_or_default().to_string_lossy();
        self.titles.push(match (spaces, &layout) {
            (Spaces::Sheet(_, title), _) if !title.is_empty() => title.clone(),
            (_, Some(layout)) => format!("{name} - {layout}"),
            (_, None) => name.into_owned(),
        });
        self.sheets.push(PublishedSheet {
            drawing: drawing.to_string_lossy().into_owned(),
            layout,
        });
        self.streams.push(stream);
    }

    fn drawing(&mut self, path: &Path, snapshot: &Snapshot, spaces: &Spaces) -> Result<()> {
        let settings = PlotParams::default();
        let names = spaces.names(snapshot);
        if self.streams.len() + names.len().max(1) > MAX_LAYOUTS {
            return Err(script::limit("publish_pages", MAX_LAYOUTS));
        }
        if names.is_empty() {
            match model_page(snapshot, &settings) {
                Ok((stream, _)) => self.add(path, None, spaces, stream),
                Err(error) => self.fail(path, None, error),
            }
        }
        for name in names {
            match layout_page(snapshot, &name, &settings) {
                Ok((stream, missing)) => {
                    self.tables_missing += u64::from(missing);
                    self.add(path, Some(name), spaces, stream);
                }
                Err(error) => self.fail(path, Some(name), error),
            }
        }
        Ok(())
    }
}

fn publish(ctx: &mut Context<'_>, p: PublishParams) -> Result<PublishResult> {
    let target = Path::new(&p.path);
    if !target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return Err(Error::new(codes::PLOT_FORMAT_UNKNOWN));
    }
    check_target_writable(ctx.session(), target)?;
    let drawings = listed(ctx, p.sheets)?;
    let mut pages = Pages::default();
    let count = drawings.len();
    // The sheets of a set that are layouts of one drawing often follow each other.
    let mut last: Option<(PathBuf, Snapshot)> = None;
    for (index, (path, spaces)) in drawings.into_iter().enumerate() {
        ctx.checkpoint()?;
        #[expect(clippy::cast_precision_loss, reason = "at most 1000 drawings")]
        ctx.progress(index as f64 / count as f64, PROGRESS.message_id);
        let known = last.take().filter(|(of, _)| *of == path);
        let snapshot = match known {
            Some((_, snapshot)) => snapshot,
            None => match read(ctx, &path) {
                Ok(snapshot) => {
                    pages.references_missing += references_missing(&snapshot);
                    snapshot
                }
                Err(error) => {
                    pages.fail(&path, None, error);
                    continue;
                }
            },
        };
        pages.drawing(&path, &snapshot, &spaces)?;
        last = Some((path, snapshot));
    }
    if pages.streams.is_empty() {
        let none = || Error::new(codes::PUBLISH_EMPTY);
        return Err(pages.error.unwrap_or_else(none));
    }
    let mut write = WriteOptions {
        limits: *ctx.limits(),
        outline: bookmarks(&pages.titles.iter().collect::<Vec<_>>()),
        ..WriteOptions::default()
    };
    let streams: Vec<&PlotStream> = pages.streams.iter().collect();
    let written = write_pdf(&streams, &mut write)?;
    ctx.checkpoint()?;
    let warnings = write_atomic(ctx.session(), target, &written.bytes)?;
    let mut report = written.report;
    report.header.file_name = Some(p.path.clone());
    draftbuilder_io::report::note(
        &mut report,
        draftbuilder_io::error::PLOT_STYLE_TABLE_MISSING,
        "PLOT_STYLE_TABLE",
        pages.tables_missing,
    );
    Ok(PublishResult {
        path: p.path,
        sheets: pages.sheets,
        failed: pages.failed,
        references_missing: pages.references_missing,
        report: serde_json::to_value(&report)
            .map_err(|_| Error::new(arc_command::error::codes::RESULT_INVALID))?,
        warnings,
    })
}

/// The key of the prompt for the drawings, whose paths a window completes.
pub(crate) const DRAWINGS_KEY: &str = "drawings";

fn next(state: &PromptState<'_>) -> Result<Step> {
    let ask =
        |key: &str, message: Message| Ok(Step::Ask(Prompt::new(key, message.message_id, text(1))));
    let Some(PromptInput::Text(drawings)) = state.answer(DRAWINGS_KEY) else {
        return ask(DRAWINGS_KEY, DRAWINGS);
    };
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return ask("path", PATH);
    };
    let sheets: Vec<_> = split(drawings)
        .map(|drawing| serde_json::json!({"drawing": drawing}))
        .collect();
    done(serde_json::json!({"path": path, "sheets": sheets}))
}

/// The paths of the typed text `drawings`, with a semicolon between them and with or without quotes.
pub(crate) fn split(drawings: &str) -> impl Iterator<Item = &str> {
    let paths = drawings
        .split(';')
        .map(|path| path.trim().trim_matches('"'));
    paths.filter(|path| !path.is_empty())
}

/// Registers `draftbuilder.plot.publish`.
///
/// # Errors
/// `cmd.duplicate` when the identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        CommandSpec::new(PUBLISH, LABEL.message_id, DESCRIPTION.message_id, publish)
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([
                Permission::Read,
                Permission::FileRead,
                Permission::FileWrite,
            ])
            .with_prompt(machine(next, accept_all)),
    )
}

#[cfg(test)]
mod tests {
    use super::order;

    #[test]
    fn numbers_in_names_are_in_their_order() {
        let mut names = ["A10.dxf", "a2.dxf", "B1.dxf", "a2b.dxf", "a.dxf"];
        names.sort_by_key(|name| order(name));
        assert_eq!(names, ["a.dxf", "a2.dxf", "a2b.dxf", "A10.dxf", "B1.dxf"]);
    }
}
