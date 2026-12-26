//! `script --folder <dir>`: runs the script on every drawing (`.dxf`, `.dwg`) directly in a folder
//! (DB-AUTO-011, DB-PLOT-037), each in a document of its own, in the order of the file names.
//!
//! A drawing that fails does not stop the others. With `--save` a drawing whose script succeeded is
//! written back to its file as DXF. The text `{drawing}` in the script is the file name of the drawing
//! without its extension, so a plot can have a file of its own for each drawing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_base::Error;
use arc_command::error::codes;
use arc_command::headless::{self, Exit, Product};
use arc_command::{Invocation, Invoker, Permission, Session, Surface};
use arc_doc::Document;
use draftbuilder_commands::{open, save};
use serde_json::{Value, json};

/// The text of a script that stands for the name of the drawing.
const DRAWING: &str = "{drawing}";

/// The drawings directly in `folder`, sorted by name. The list is complete before the first script runs, so
/// a file that a script writes there is not run on.
fn drawings(folder: &Path) -> Result<Vec<PathBuf>, Error> {
    let io = |e: std::io::Error| Error::new(codes::PATH_IO).with_source(e);
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(io)? {
        let path = entry.map_err(io)?.path();
        let known = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dxf") || e.eq_ignore_ascii_case("dwg"));
        if known && path.is_file() {
            files.push(path);
        }
    }
    if files.is_empty() {
        return Err(Error::new(codes::CLI_USAGE).with_detail("reason", "folder_without_drawings"));
    }
    files.sort();
    Ok(files)
}

/// The script for the drawing at `path`. A name with a quote, a backslash or a control character could
/// add input of its own to the script, so a script that uses the name refuses it.
fn text_for(text: &str, path: &Path) -> Result<String, Error> {
    if !text.contains(DRAWING) {
        return Ok(text.to_owned());
    }
    let name = path.file_stem().and_then(|n| n.to_str()).filter(|n| {
        !n.chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\'))
    });
    let name = name.ok_or_else(|| {
        Error::new(draftbuilder_commands::error::codes::NAME_INVALID)
            .with_detail("name", path.to_string_lossy().into_owned())
    })?;
    Ok(text.replace(DRAWING, name))
}

/// The preservation report of the command `id` on the file `path`. `initial` keeps the opening out of
/// the undo steps of the script.
fn file_command(
    id: &str,
    path: &Path,
    initial: bool,
    document: &Document,
    product: &Product,
    session: &Session,
    seed: u64,
) -> Result<Value, Error> {
    let path = path
        .to_str()
        .ok_or_else(|| Error::new(codes::PATH_IO).with_detail("reason", "utf8"))?;
    let invocation = Invocation {
        seed,
        initial,
        ..Invocation::new(id, json!({"path": path}))
    };
    let mut outcome = Invoker::new(&product.registry).invoke(document, session, invocation)?;
    Ok(outcome
        .value
        .get_mut("report")
        .map(Value::take)
        .unwrap_or_default())
}

/// Opens the drawing at `path`, runs `text` on it and saves it when `keep` is set, filling in `row`.
#[allow(clippy::too_many_arguments, reason = "the parts of one run")]
fn drawing<E: Write>(
    path: &Path,
    file: &Path,
    text: &str,
    keep: bool,
    product: &Product,
    mut session: Session,
    seed: u64,
    stderr: &mut E,
    row: &mut Value,
) -> Result<(), Error> {
    let text = text_for(text, path)?;
    let document = Document::new(Arc::clone(&product.types), Arc::clone(&product.evaluators))?;
    draftbuilder_commands::install(&document);
    // `--folder` and `--save` are the permission to open and to save; the script has that of the flags.
    let all = [Permission::Read, Permission::Edit]
        .into_iter()
        .chain([Permission::FileRead, Permission::FileWrite]);
    let mut files = Session::new(Surface::CommandLine, all);
    files.roots = session.roots.clone();
    files.clock = Arc::clone(&session.clock);
    row["opened"] = file_command(open::OPEN_ID, path, true, &document, product, &files, seed)?;
    let report = crate::lisp::run_file(
        file,
        &document,
        &product.registry,
        &mut session,
        &text,
        seed,
        stderr,
    );
    row["script"] = report.to_json();
    if let Some(failure) = report.failure {
        return Err(failure.error);
    }
    if keep {
        row["saved"] = file_command(save::SAVE_ID, path, false, &document, product, &files, seed)?;
    }
    Ok(())
}

/// Runs `text` on every drawing in `folder` and returns the report with the exit code: the one of the
/// first drawing that failed. Each failure goes to standard error as it happens.
///
/// # Errors
/// `cmd.path.io` for a folder that cannot be read and `cmd.cli.usage` for one without a drawing.
#[expect(clippy::too_many_arguments, reason = "the parts of one run")]
pub fn run<E: Write>(
    folder: &Path,
    script: &Path,
    text: &str,
    keep: bool,
    product: &Product,
    session: impl Fn() -> Result<Session, Error>,
    seed: impl Fn() -> u64,
    stderr: &mut E,
) -> Result<(Value, Exit), Error> {
    let mut rows = Vec::new();
    let mut failed = 0_usize;
    let mut exit = Exit::Success;
    for path in drawings(folder)? {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut row = json!({
            "file": file, "opened": null, "script": null, "saved": null, "error": null
        });
        let result = drawing(
            &path,
            script,
            text,
            keep,
            product,
            session()?,
            seed(),
            stderr,
            &mut row,
        );
        if let Err(error) = result {
            row["error"] = json!(error.code());
            let code = headless::report_error(error.with_detail("file", file), stderr);
            if failed == 0 {
                exit = code;
            }
            failed += 1;
        }
        rows.push(row);
    }
    Ok((json!({"drawings": rows, "failed": failed}), exit))
}
