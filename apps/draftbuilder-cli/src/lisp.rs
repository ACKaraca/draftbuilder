//! Lisp routines (DB-AUTO-015, DB-AUTO-030): `script` with a file named `.lsp`.
//!
//! The routine runs in a process of its own (ADR-0005): this program starts itself again with the
//! hidden argument [`HOST`], and answers the requests of that process with
//! [`draftbuilder_commands::routine::serve`]. A routine that fails or hangs therefore cannot reach
//! the drawing or the program. What the routine prints goes to standard error, a line at a time.

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use arc_base::Error;
use arc_command::{Registry, Session};
use arc_doc::Document;
use draftbuilder_commands::error::codes;
use draftbuilder_commands::routine;
use draftbuilder_commands::script::{self, Failure, Report};
use serde_json::json;

/// The first argument of the process that runs a routine.
pub const HOST: &str = "lisp-host";

/// The report of a run that could not start.
fn not_started(source: std::io::Error) -> Report {
    Report {
        failure: Some(Failure {
            line: 0,
            text: String::new(),
            command: None,
            error: Error::new(codes::ROUTINE_STOPPED).with_source(source),
        }),
        ..Report::default()
    }
}

/// Runs the text of `file` on `document`: a routine when the file is named `.lsp`, a script
/// otherwise.
pub fn run_file<E: Write>(
    file: &Path,
    document: &Document,
    registry: &Registry,
    session: &mut Session,
    text: &str,
    seed: u64,
    stderr: &mut E,
) -> Report {
    if !file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lsp"))
    {
        return script::run(document, registry, session, text, seed, stderr);
    }
    let child = std::env::current_exe().and_then(|program| {
        Command::new(program)
            .arg(HOST)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    });
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return not_started(error),
    };
    let mut unfinished = String::new();
    let mut show = |line: &str| {
        let record = json!({"level": "info", "event": "routine.print", "detail": line});
        let _ = writeln!(stderr, "{record}");
    };
    let report = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut input), Some(output)) => routine::serve(
            document,
            registry,
            session,
            (
                &file.file_name().unwrap_or_default().to_string_lossy(),
                text,
            ),
            seed,
            &mut BufReader::new(output),
            &mut input,
            &mut |text| {
                unfinished.push_str(text);
                while let Some((line, rest)) = unfinished.split_once('\n') {
                    if !line.is_empty() {
                        show(line);
                    }
                    unfinished = rest.to_owned();
                }
            },
        ),
        _ => not_started(std::io::ErrorKind::BrokenPipe.into()),
    };
    if !unfinished.is_empty() {
        show(&unfinished);
    }
    // The routine is over, or it is not to go on.
    let _ = child.kill();
    let _ = child.wait();
    report
}
