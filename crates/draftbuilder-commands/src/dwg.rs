//! DWGOUT (`draftbuilder.drawing.export_dwg`): writes a copy of the drawing as a DWG file.
//!
//! The file is always a new one: a path that holds something already is refused, so neither the drawing a
//! copy is made of nor any other file is touched, and the open document keeps its own file. The copy has a
//! fingerprint of its own. `arc-io-dwg` reads the file again before it is written to the disk and compares
//! it with the drawing; the result names what the copy lacks or holds in another form. This module is the
//! only place that writes DWG (ADR-0010).

use std::collections::BTreeMap;
use std::path::Path;

use arc_base::{Error, Result};
use arc_command::{
    Context, Permission, Prompt, PromptInput, PromptState, Registry, Step, UndoBehavior,
};
use arc_draft_dxf::commands::DxfVersion;
use arc_io_dxf::{LossReport, Outcome};
use draftbuilder_io::report::merge;
use draftbuilder_io::save::{Request, export};
use draftbuilder_model::database::Database;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::draw::create::{done, machine};
use crate::draw::spec;
use crate::error::{Message, SAVE_PROGRESS, codes};
use crate::open::{Format, fresh_fingerprint};
use crate::save::{check_target_writable, refuse_dropped, set_header, write_atomic};
use crate::text::text;

/// The identifier of the command DWGOUT runs.
pub const EXPORT: &str = "draftbuilder.drawing.export_dwg";

const LABEL: Message = Message {
    message_id: "db-cmd-dwg-export-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-dwg-export-description",
};
const PATH: Message = Message {
    message_id: "db-prompt-dwg-path",
};
const VERSION: Message = Message {
    message_id: "db-prompt-dwg-version",
};
const NEWEST: &str = "2018";

/// Parameters of `draftbuilder.drawing.export_dwg`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DwgExportParams {
    /// The file to write, inside the session's write roots; its name ends in `.dwg` and it does not exist
    /// yet.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The version to write; the default is the newest.
    #[serde(default)]
    pub version: DxfVersion,
}

/// Objects of one type.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectCount {
    /// The type, by its name in the file.
    pub kind: String,
    /// The number of objects.
    pub count: u64,
}

/// The result of `draftbuilder.drawing.export_dwg`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DwgExportResult {
    /// The file.
    pub path: String,
    /// The version of the file.
    pub version: DxfVersion,
    /// The bytes written.
    pub bytes: u64,
    /// The entities of the drawing, in its spaces and blocks.
    pub entities: u64,
    /// What the drawing has and the file does not, by type.
    pub missing: Vec<ObjectCount>,
    /// The objects that are in the file with other values, by type.
    pub changed: Vec<ObjectCount>,
    /// The curves that keep their shape, but not the points they were drawn through: a DWG file holds one or
    /// the other.
    pub curves_without_fit_points: u64,
    /// The loss report of the writing.
    pub report: serde_json::Value,
    /// Warnings about a file that is in place, as those of `draftbuilder.drawing.save`.
    pub warnings: Vec<String>,
}

/// Refuses a name of another format, and a path that holds something already.
fn check_path(path: &str) -> Result<()> {
    let path = Path::new(path);
    if !matches!(Format::of_path(path), Ok(Format::Dwg)) {
        return Err(Error::new(codes::NAME_NOT_DWG));
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(Error::new(codes::TARGET_EXISTS)),
        Err(e) => Err(Error::new(arc_command::error::codes::PATH_IO).with_source(e)),
    }
}

/// The objects of the report that `counts` takes, by type.
fn by_kind(
    report: &LossReport,
    counts: impl Fn(&arc_io_dxf::LossItem) -> bool,
) -> Result<Vec<ObjectCount>> {
    let mut found: BTreeMap<String, u64> = BTreeMap::new();
    for item in report.items.iter().filter(|item| counts(item)) {
        let value = serde_json::to_value(item)
            .map_err(|_| Error::new(arc_command::error::codes::RESULT_INVALID))?;
        let kind = item.record_kind.clone().unwrap_or_default();
        *found.entry(kind).or_default() += value["arguments"]["count"].as_u64().unwrap_or(1);
    }
    let found = found.into_iter();
    Ok(found
        .map(|(kind, count)| ObjectCount { kind, count })
        .collect())
}

fn export_dwg(ctx: &mut Context<'_>, p: DwgExportParams) -> Result<DwgExportResult> {
    let path = Path::new(&p.path);
    // The write roots come first: a refused folder does not tell what it holds.
    ctx.session().roots.check_write(path)?;
    check_path(&p.path)?;
    check_target_writable(ctx.session(), path)?;
    let source = ctx.snapshot().clone();
    let space = crate::model_space(&source).ok_or_else(|| Error::new(codes::NO_MODEL_SPACE))?;
    let request = Request {
        fingerprint: fresh_fingerprint(ctx)?,
        fingerprint_assigned: true,
        version_guid: fresh_fingerprint(ctx)?,
        floor: Database::of(&source).top(),
        annotation_scale: crate::annotation::stored(&source),
    };
    let mut exported = export(&source, space, &request)?;
    crate::links::write_paths(&source, &mut exported.drawing, path);
    for variable in crate::settings::header::header_values(&source) {
        set_header(&mut exported.drawing, variable);
    }
    let as_json = |report: &LossReport| {
        serde_json::to_value(report)
            .map_err(|_| Error::new(arc_command::error::codes::RESULT_INVALID))
    };
    refuse_dropped(&as_json(&exported.report)?)?;
    ctx.progress(0.5, SAVE_PROGRESS.message_id);
    ctx.checkpoint()?;
    let options = arc_io_dwg::WriteOptions {
        version: p.version.version(),
        ..arc_io_dwg::WriteOptions::default()
    };
    let output = arc_io_dwg::write(&exported.drawing, &options)?;
    ctx.checkpoint()?;
    // Records without a drawing of their own, such as unused styles, are only in the report.
    let missing = |item: &arc_io_dxf::LossItem| {
        item.outcome == Outcome::Dropped && item.reason != "io.dwg.object_not_written"
    };
    let changed = by_kind(&output.report, |i| i.reason == "io.dwg.entity_changed")?;
    let curves = by_kind(&output.report, |i| i.reason == "io.dwg.fit_points_dropped")?;
    let mut report = exported.report;
    merge(&mut report, &output.report);
    let missing = by_kind(&report, missing)?;
    check_path(&p.path)?;
    let warnings = write_atomic(ctx.session(), path, &output.bytes)?;
    Ok(DwgExportResult {
        version: p.version,
        bytes: u64::try_from(output.bytes.len()).unwrap_or(u64::MAX),
        entities: exported.entities,
        missing,
        changed,
        curves_without_fit_points: curves.iter().map(|c| c.count).sum(),
        report: as_json(&report)?,
        warnings,
        path: p.path,
    })
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1))));
    };
    let Some(PromptInput::Text(version)) = state.answer("version") else {
        return Ok(Step::Ask(
            Prompt::new("version", VERSION.message_id, text(1))
                .with_default(PromptInput::Text(NEWEST.to_owned())),
        ));
    };
    done(serde_json::json!({"path": path, "version": version}))
}

fn check(_: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("path", PromptInput::Text(path)) => check_path(path),
        ("version", PromptInput::Text(version)) => {
            serde_json::from_value::<DxfVersion>(serde_json::json!(version))
                .map(|_| ())
                .map_err(|_| Error::new(codes::VERSION_UNKNOWN))
        }
        _ => Ok(()),
    }
}

/// Registers `draftbuilder.drawing.export_dwg` (permission classes `read` and `file_write`).
///
/// # Errors
/// `cmd.duplicate` when the identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        spec(EXPORT, LABEL, DESCRIPTION, export_dwg)
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read, Permission::FileWrite])
            .with_prompt(machine(next, check)),
    )
}
