//! Lisp routines (DB-AUTO-015, DB-AUTO-016, DB-AUTO-020): the application's end of a routine that runs
//! in a process of its own (ADR-0005).
//!
//! [`serve`] answers the requests the process writes, one in a line, until the routine ends. The
//! messages are those of `draftbuilder_lisp::host`. A `command` call of a routine is typed text for the
//! engine that runs scripts ([`crate::script`]), so the prompts, the picks by point, the units and
//! the permission checks are the same.
//!
//! All changes of a routine are one undo step. A routine that fails, or whose process ends early,
//! changes nothing. The process is not trusted: a request is limited in size, and files are read only
//! through the read roots of the session.
//!
//! `UNDO` with `BEGIN` or `END`, which routines write around their commands to make one step of them,
//! does nothing, because the whole routine is one step. The other forms of `UNDO` are refused in a
//! routine.

use std::io::{BufRead, Read, Write};
use std::path::Path;

use arc_base::{Error, Result};
use arc_command::{Accept, Invocation, Invoker, Registry, Session};
use arc_doc::Document;
use serde_json::{Value, json};

use crate::error::codes;
use crate::script::{self, Engine, Failure, Report};
use crate::vocabulary::history_words as words;

/// The longest request, in bytes (64 MiB).
pub const MAX_REQUEST_BYTES: u64 = 64 * 1024 * 1024;

/// The most answers a routine may type in one run.
pub const MAX_ANSWERS: usize = 10_000_000;

/// How a request ended.
enum Reply {
    /// The answer.
    Answer(Value),
    /// The routine is over: it failed with this code and text, or it did not.
    Finish(Option<(String, String)>),
}

/// The application's side of one run.
struct Run<'a> {
    engine: Engine<'a>,
    report: Report,
    name: &'a str,
    text: &'a str,
    /// Whether the last answer started `UNDO`, so the next one says what it does.
    undoing: bool,
    /// Shows the output of the routine.
    print: &'a mut dyn FnMut(&str),
}

fn protocol() -> Error {
    Error::new(arc_command::error::codes::PROTOCOL_INVALID_REQUEST)
}

/// The text of the parameter `name`.
fn text_of<'v>(params: &'v Value, name: &str) -> Result<&'v str> {
    params[name].as_str().ok_or_else(protocol)
}

/// `typed` without the prefixes of a command name.
fn plain_word(typed: &str) -> String {
    typed
        .trim()
        .trim_start_matches(['_', '.', '-', '\''])
        .to_ascii_uppercase()
}

impl Run<'_> {
    fn answer(&mut self, session: &mut Session, method: &str, params: &Value) -> Result<Reply> {
        Ok(Reply::Answer(match method {
            "routine.source" => match params.get("path") {
                None => json!({"name": self.name, "text": self.text}),
                Some(_) => {
                    let path = text_of(params, "path")?;
                    let text = script::read(&session.roots, Path::new(path))?;
                    json!({"name": path, "text": text})
                }
            },
            "routine.print" => {
                (self.print)(text_of(params, "text")?);
                Value::Null
            }
            "routine.finish" => {
                let failure = &params["failure"];
                let field = |name: &str| failure[name].as_str().unwrap_or_default().to_owned();
                return Ok(Reply::Finish(
                    (!failure.is_null()).then(|| (field("code"), field("text"))),
                ));
            }
            "command.prompt" => {
                self.typed(session, text_of(params, "text")?)?;
                Value::Null
            }
            "command.cancel" => {
                self.undoing = false;
                self.engine.line.cancel();
                Value::Null
            }
            "settings.get" => {
                let params = json!({"name": text_of(params, "name")?});
                match self.setting(session, "draftbuilder.settings.get", params)? {
                    Some(value) => json!({"value": value["value"]}),
                    None => Value::Null,
                }
            }
            "settings.set" => {
                let (name, value) = (text_of(params, "name")?, text_of(params, "text")?);
                let params = json!({"name": name, "value": value});
                let set = self.setting(session, "draftbuilder.settings.set", params)?;
                json!(set.is_some())
            }
            _ => return Err(protocol()),
        }))
    }

    /// Runs a command of the settings; `None` when the setting does not exist.
    fn setting(&self, session: &mut Session, id: &str, params: Value) -> Result<Option<Value>> {
        let invocation = Invocation {
            seed: self.engine.seed,
            ..Invocation::new(id, params)
        };
        let ran =
            Invoker::new(self.engine.registry).invoke(self.engine.document, session, invocation);
        match ran {
            Ok(outcome) => Ok(Some(outcome.value)),
            Err(error) if error.code() == crate::settings::codes::SETTING_UNKNOWN.code => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Gives one answer of a `command` call to the command line.
    fn typed(&mut self, session: &mut Session, typed: &str) -> Result<()> {
        if self.report.lines >= MAX_ANSWERS {
            return Err(script::limit("routine_answers", MAX_ANSWERS));
        }
        if typed.len() > script::MAX_LINE_BYTES {
            return Err(script::limit("line_bytes", script::MAX_LINE_BYTES));
        }
        self.report.lines += 1;
        if std::mem::take(&mut self.undoing) {
            return match plain_word(typed).as_str() {
                "BE" | "BEGIN" | "E" | "END" => Ok(()),
                _ => Err(Error::new(codes::HISTORY_FORM)),
            };
        }
        let Some(active) = self.engine.line.active() else {
            // An Enter too many would repeat the last command.
            if typed.trim().is_empty() {
                return Ok(());
            }
            let word = plain_word(typed);
            if word == words::UNDO {
                self.undoing = true;
                return Ok(());
            }
            let lines = self.report.lines;
            return self.engine.step(session, typed, lines, &mut self.report);
        };
        // `_Close` names the option `Close` in every language.
        let options = active.prompt().is_some_and(|prompt| {
            prompt
                .accepts
                .iter()
                .any(|accept| matches!(accept, Accept::Keyword { .. }))
        });
        let typed = typed
            .strip_prefix('_')
            .filter(|rest| options && rest.starts_with(char::is_alphanumeric))
            .unwrap_or(typed);
        let lines = self.report.lines;
        self.engine.step(session, typed, lines, &mut self.report)
    }
}

/// The error as the routine sees it: the code, and what the error says about it.
fn error_text(error: &Error) -> String {
    use std::fmt::Write;

    let mut text = error.code().to_owned();
    for (name, value) in error.arguments() {
        let _ = write!(text, " {name}={}", json!(value));
    }
    text
}

/// Reads one request; `None` when the process ended.
fn request(input: &mut impl BufRead) -> Result<Option<Value>> {
    let mut line = Vec::new();
    let read = input
        .by_ref()
        .take(MAX_REQUEST_BYTES)
        .read_until(b'\n', &mut line);
    if read.is_err() || line.last() != Some(&b'\n') {
        return Ok(None);
    }
    serde_json::from_slice(&line)
        .map(Some)
        .map_err(|_| protocol())
}

/// Answers the requests of the routine until it ends.
fn converse(
    run: &mut Run<'_>,
    session: &mut Session,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<()> {
    let stopped = || Error::new(codes::ROUTINE_STOPPED);
    loop {
        let message = request(input)?.ok_or_else(stopped)?;
        let method = message["method"].as_str().ok_or_else(protocol)?;
        let reply = run.answer(session, method, &message["params"]);
        let ended = match &reply {
            Ok(Reply::Finish(failure)) => Some(failure.clone()),
            _ => None,
        };
        let id = &message["id"];
        let line = match reply {
            Ok(Reply::Answer(result)) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Ok(Reply::Finish(_)) => json!({"jsonrpc": "2.0", "id": id, "result": null}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": {
                "code": -32000, "message": error_text(&error), "data": {"code": error.code()},
            }}),
        };
        let sent = writeln!(output, "{line}").and_then(|()| output.flush());
        match ended {
            Some(None) => return run.engine.pending().map_or(Ok(()), Err),
            Some(Some((code, text))) => {
                return Err(Error::new(codes::ROUTINE_FAILED)
                    .with_arg("text", text)
                    .with_detail("reason", code));
            }
            None => sent.map_err(|e| stopped().with_source(e))?,
        }
    }
}

/// Runs the routine `text`, named `name` in its errors, in the process at the other end of `input` and
/// `output`, on `document` with `session`. What the routine prints goes to `print`.
///
/// The changes are one undo step. When the report has a failure, there are none.
#[expect(clippy::too_many_arguments, reason = "the parts of one run")]
pub fn serve(
    document: &Document,
    registry: &Registry,
    session: &mut Session,
    (name, text): (&str, &str),
    seed: u64,
    input: &mut impl BufRead,
    output: &mut impl Write,
    print: &mut dyn FnMut(&str),
) -> Report {
    let mut run = Run {
        engine: Engine::new(document, registry, seed),
        report: Report::default(),
        name,
        text,
        undoing: false,
        print,
    };
    let result = document
        .begin_group(name)
        .wait()
        .and_then(|_| converse(&mut run, session, input, output));
    let command = script::waiting_command(&run.engine.line);
    run.engine.line.cancel();
    let result = match result {
        Ok(()) => document.end_group().wait().map(|_| ()),
        Err(error) => {
            // The first error is the one to tell; a rollback that fails as well is named in it.
            Err(match document.fail_group().wait() {
                Ok(_) => error,
                Err(rollback) => error.with_detail("rollback", rollback.code()),
            })
        }
    };
    let mut report = run.report;
    report.skipped = run.engine.skipped;
    if let Err(error) = result {
        report.failure = Some(Failure {
            line: 0,
            text: String::new(),
            command,
            error,
        });
    }
    report
}
