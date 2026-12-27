//! Lisp routines (DB-AUTO-015, DB-AUTO-016, DB-AUTO-020): the application's end of a routine that runs
//! in a process of its own (ADR-0005).
//!
//! [`serve`] answers the requests the process writes, one in a line, until the routine ends. The
//! messages are those of `draftbuilder_lisp::host`. A `command` call of a routine is typed text for the
//! engine that runs scripts ([`crate::script`]), so the prompts, the picks by point, the units and
//! the permission checks are the same. Objects are read, changed and selected by their group codes
//! (`objects`), and each change is a command as well.
//!
//! All changes of a routine are one undo step. A routine that fails, or whose process ends early,
//! changes nothing. The process is not trusted: a request is limited in size, and files are read and
//! written only through the roots of the session (`files`).
//!
//! `UNDO` with `BEGIN` or `END`, which routines write around their commands to make one step of them,
//! does nothing, because the whole routine is one step. The other forms of `UNDO` are refused in a
//! routine.

mod files;
mod filter;
mod objects;

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

use arc_base::{Error, ObjectId, Result};
use arc_command::{Accept, Invocation, Invoker, Permission, Registry, Session};
use arc_doc::Document;
use serde_json::{Value, json};

use crate::error::codes;
use crate::script::{self, Engine, Failure, Place, Report};
use crate::vocabulary::history_words as words;
use files::Files;
use objects::Objects;

/// The longest request, in bytes (64 MiB).
pub const MAX_REQUEST_BYTES: u64 = 64 * 1024 * 1024;

/// The most answers a routine may type in one run.
pub const MAX_ANSWERS: usize = 10_000_000;

/// The longest answer, in bytes: the names of the most objects that a command takes.
const MAX_ANSWER_BYTES: usize = 512 * 1024;

/// What the application does with a request.
pub(crate) enum Reply {
    /// Sends this answer.
    Answer(Value),
    /// Sends the next text to run.
    Source,
    /// Shows this text.
    Print(String),
    /// Lets the user give the next answer of the command that waits.
    Pause,
    /// Asks the user; the parameters say what for.
    Input(Value),
    /// The text ran to its end, or failed with a code and a text. The names of the commands that are
    /// defined now follow.
    Finish(Option<(String, String)>, Vec<String>),
}

/// The command line of one run and what it did.
pub(crate) struct Run {
    pub(crate) engine: Engine,
    pub(crate) report: Report,
    /// The folder of the file names that name none.
    folder: Option<PathBuf>,
    /// The file of the drawing.
    drawing: Option<PathBuf>,
    /// Whether the last answer started `UNDO`, so the next one says what it does.
    undoing: bool,
    /// The answers of a selection prompt, until Enter gives them together.
    gathered: Vec<String>,
    objects: Objects,
    files: Files,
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

/// A word of a selection without the mark of a name that is the same in every language.
fn plain_selection(typed: &str) -> &str {
    typed.trim().trim_start_matches('_')
}

/// Whether `typed` says what a selection prompt selects: objects, points, or a method. A routine gives
/// them one at a time and ends them with Enter.
fn is_selection(typed: &str) -> bool {
    let word = plain_selection(typed);
    let methods = ["W", "C", "ALL", "L", "LAST", "P", "PREVIOUS"];
    let one = |part: &str| part.parse::<ObjectId>().is_ok() || script::plain_point(part).is_some();
    methods.iter().any(|m| word.eq_ignore_ascii_case(m))
        || (!word.is_empty() && word.split_whitespace().all(one))
}

/// Runs a command of the settings; `None` when the setting does not exist.
fn setting(
    place: Place<'_>,
    session: &mut Session,
    id: &str,
    params: Value,
) -> Result<Option<Value>> {
    let invocation = Invocation {
        seed: place.seed,
        ..Invocation::new(id, params)
    };
    match Invoker::new(place.registry).invoke(place.document, session, invocation) {
        Ok(outcome) => Ok(Some(outcome.value)),
        Err(error) if error.code() == crate::settings::codes::SETTING_UNKNOWN.code => Ok(None),
        Err(error) => Err(error),
    }
}

impl Run {
    pub(crate) fn new(folder: Option<PathBuf>, drawing: Option<PathBuf>) -> Self {
        Self {
            engine: Engine::new(),
            report: Report::default(),
            folder,
            drawing,
            undoing: false,
            gathered: Vec::new(),
            objects: Objects::new(),
            files: Files::default(),
        }
    }

    /// The name of the drawing's file or its folder, which routines ask for as settings.
    fn drawing_name(&self, setting: &str) -> Option<String> {
        let path = self.drawing.as_deref();
        if setting.eq_ignore_ascii_case("DWGNAME") {
            let name = path.and_then(Path::file_name);
            Some(name.map_or_else(String::new, |n| n.to_string_lossy().into_owned()))
        } else if setting.eq_ignore_ascii_case("DWGPREFIX") {
            // The folder ends with a separator, as routines add the name of a file to it.
            let folder = path.and_then(Path::parent).map(|p| p.join(""));
            Some(folder.map_or_else(String::new, |f| f.to_string_lossy().into_owned()))
        } else {
            None
        }
    }

    /// The text of the routine file `path`; a name without an ending is a `.lsp` file.
    fn source(&self, session: &Session, path: &str) -> Result<String> {
        if !session.permissions.contains(&Permission::FileRead) {
            return Err(Error::new(arc_command::error::codes::PERMISSION_DENIED)
                .with_detail("permission", "file_read"));
        }
        let mut file = PathBuf::from(path);
        if file.extension().is_none() {
            file.set_extension("lsp");
        }
        if let Some(folder) = &self.folder {
            file = folder.join(file);
        }
        script::read(&session.roots, &file)
    }

    pub(crate) fn answer(
        &mut self,
        place: Place<'_>,
        session: &mut Session,
        method: &str,
        params: &Value,
    ) -> Result<Reply> {
        Ok(Reply::Answer(match method {
            "routine.source" => match params.get("path") {
                None => return Ok(Reply::Source),
                Some(_) => {
                    let path = text_of(params, "path")?;
                    json!({"name": path, "text": self.source(session, path)?})
                }
            },
            "routine.print" => return Ok(Reply::Print(text_of(params, "text")?.to_owned())),
            "routine.finish" => {
                let failure = &params["failure"];
                let field = |name: &str| failure[name].as_str().unwrap_or_default().to_owned();
                let commands = params["commands"].as_array().into_iter().flatten();
                let failed = (!failure.is_null()).then(|| (field("code"), field("text")));
                let written = self.files.close_all(session);
                let failed = failed.or_else(|| {
                    let error = written.err()?;
                    Some((error.code().to_owned(), error_text(&error)))
                });
                return Ok(Reply::Finish(
                    failed,
                    commands
                        .filter_map(|name| name.as_str().map(str::to_owned))
                        .collect(),
                ));
            }
            "input.get" => return Ok(Reply::Input(params.clone())),
            "command.pause" => return Ok(Reply::Pause),
            "command.prompt" => {
                self.typed(place, session, text_of(params, "text")?)?;
                Value::Null
            }
            "command.cancel" => {
                self.undoing = false;
                self.gathered.clear();
                self.engine.line.cancel();
                Value::Null
            }
            "settings.get" => {
                let name = text_of(params, "name")?;
                if let Some(value) = self.drawing_name(name) {
                    return Ok(Reply::Answer(json!({"value": value})));
                }
                let params = json!({"name": name});
                match setting(place, session, "draftbuilder.settings.get", params)? {
                    Some(value) => json!({"value": value["value"]}),
                    None => Value::Null,
                }
            }
            "settings.set" => {
                let (name, value) = (text_of(params, "name")?, text_of(params, "text")?);
                let params = json!({"name": name, "value": value});
                let set = setting(place, session, "draftbuilder.settings.set", params)?;
                json!(set.is_some())
            }
            _ => {
                let folder = self.folder.clone();
                let at = |path: &str| {
                    folder
                        .as_ref()
                        .map_or_else(|| path.into(), |f| f.join(path))
                };
                match self.files.answer(session, at, method, params)? {
                    Some(answer) => answer,
                    None => {
                        let answer = self.objects.answer(place, session, method, params)?;
                        answer.ok_or_else(protocol)?
                    }
                }
            }
        }))
    }

    /// Gives one answer of a `command` call to the command line.
    fn typed(&mut self, place: Place<'_>, session: &mut Session, typed: &str) -> Result<()> {
        if self.report.lines >= MAX_ANSWERS {
            return Err(script::limit("routine_answers", MAX_ANSWERS));
        }
        if typed.len() > MAX_ANSWER_BYTES {
            return Err(script::limit("line_bytes", MAX_ANSWER_BYTES));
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
            return self
                .engine
                .step(place, session, typed, lines, &mut self.report);
        };
        let selects = active.prompt().is_some_and(|prompt| {
            prompt
                .accepts
                .iter()
                .any(|accept| matches!(accept, Accept::Selection { .. }))
        });
        let mut together = String::new();
        if !selects {
            self.gathered.clear();
        } else if is_selection(typed) {
            self.gathered.push(plain_selection(typed).to_owned());
            return Ok(());
        } else if typed.trim().is_empty() && !self.gathered.is_empty() {
            together = std::mem::take(&mut self.gathered).join(" ");
        }
        let typed = if together.is_empty() {
            typed
        } else {
            together.as_str()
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
        self.engine
            .step(place, session, typed, lines, &mut self.report)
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

/// The line that answers the request `id`.
pub(crate) fn response(id: &Value, result: Result<Value>) -> String {
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": {
            "code": -32000, "message": error_text(&error), "data": {"code": error.code()},
        }}),
    }
    .to_string()
}

/// The error of a routine that failed with `code` and `text`.
pub(crate) fn failed(code: String, text: String) -> Error {
    Error::new(codes::ROUTINE_FAILED)
        .with_arg("text", text)
        .with_detail("reason", code)
}

/// The method and the parameters of a request.
pub(crate) fn method_of(message: &Value) -> Result<(&str, &Value)> {
    let method = message["method"].as_str().ok_or_else(protocol)?;
    Ok((method, &message["params"]))
}

/// Takes back the changes of the group a run opened, and returns `error`, the first error and so the one
/// to tell. A rollback that fails as well is named in it.
pub(crate) fn take_back(document: &Document, error: Error) -> Error {
    match document.fail_group().wait() {
        Ok(_) => error,
        Err(rollback) => error.with_detail("rollback", rollback.code()),
    }
}

/// Answers the requests of the routine until it ends.
fn converse(
    run: &mut Run,
    place: Place<'_>,
    session: &mut Session,
    (name, text): (&str, &str),
    input: &mut impl BufRead,
    output: &mut impl Write,
    print: &mut dyn FnMut(&str),
) -> Result<()> {
    let stopped = || Error::new(codes::ROUTINE_STOPPED);
    loop {
        let message = request(input)?.ok_or_else(stopped)?;
        let (method, params) = method_of(&message)?;
        let result = match run.answer(place, session, method, params) {
            Ok(Reply::Answer(value)) => Ok(value),
            Ok(Reply::Source) => Ok(json!({"name": name, "text": text})),
            Ok(Reply::Print(text)) => {
                print(&text);
                Ok(Value::Null)
            }
            Ok(Reply::Pause | Reply::Input(_)) => Err(Error::new(codes::ROUTINE_NO_USER)),
            Ok(Reply::Finish(None, _)) => return run.engine.pending().map_or(Ok(()), Err),
            Ok(Reply::Finish(Some((code, text)), _)) => return Err(failed(code, text)),
            Err(error) => Err(error),
        };
        writeln!(output, "{}", response(&message["id"], result))
            .and_then(|()| output.flush())
            .map_err(|e| stopped().with_source(e))?;
    }
}

/// Runs the routine `text`, named `name` in its errors, in the process at the other end of `input` and
/// `output`, on `document` with `session`. What the routine prints goes to `print`. There is no user to
/// ask, so a routine that asks for something fails.
///
/// The changes are one undo step. When the report has a failure, there are none.
#[expect(clippy::too_many_arguments, reason = "the parts of one run")]
pub fn serve(
    document: &Document,
    registry: &Registry,
    session: &mut Session,
    routine: (&str, &str),
    seed: u64,
    input: &mut impl BufRead,
    output: &mut impl Write,
    print: &mut dyn FnMut(&str),
) -> Report {
    let mut run = Run::new(None, None);
    let place = Place {
        document,
        registry,
        seed,
    };
    let result = document
        .begin_group(routine.0)
        .wait()
        .and_then(|_| converse(&mut run, place, session, routine, input, output, print));
    let command = script::waiting_command(&run.engine.line);
    let result = match result {
        Ok(()) => document.end_group().wait().map(|_| ()),
        Err(error) => Err(take_back(document, error)),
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
