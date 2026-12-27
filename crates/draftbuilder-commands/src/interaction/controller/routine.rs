//! Lisp routines in the window (DB-AUTO-015, DB-AUTO-017 to DB-AUTO-019): loading them, running the
//! commands they define, and the questions they ask.
//!
//! One process runs the routines of a drawing and keeps what they defined. It works beside the window:
//! [`Controller::advance`] answers its requests for a short time and is called again until the routine
//! ends or waits for the user. A question is a command that asks one thing ([`ASK`]), so object snaps, the
//! rubber line and typed coordinates work as in any other command. A pause in a `command` call gives that
//! command to the user for one answer.
//!
//! What a routine changes is one undo step. It is taken back when the routine fails or is stopped, and it
//! stays when the user ends the routine at one of its questions.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_base::{Error, Result};
use arc_command::prompt::{Prompt, PromptState, Step};
use arc_command::{
    Accept, Context, Permission, PointDims, PromptInput, Registry, Submitted, Surface, UndoBehavior,
};
use arc_doc::Document;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::super::gather::Shape;
use super::super::{ErrorOut, HistoryLine, LineRole, Outputs};
use super::{Controller, error_out, point_of, push_result};
use crate::draw::create::meters_per_unit;
use crate::error::{Message, codes};
use crate::precision::ucs;
use crate::routine::{self, Reply, Run};
use crate::script::{self, Place};
use crate::settings;

/// The command of a question. Only the registry of a controller has it.
pub(super) const ASK: &str = "draftbuilder.routine.ask";

/// The command that loads a routine file. Only a window has it.
pub const LOAD: &str = "draftbuilder.routine.load";

/// The questions of a routine for a file to read and for one to write. A window opens its file window for
/// them.
pub const ROUTINE_FILE: &str = "draftbuilder.routine.file";
/// See [`ROUTINE_FILE`].
pub const ROUTINE_NEW_FILE: &str = "draftbuilder.routine.new_file";

/// The word that loads a routine file: `APPLOAD <file>`.
pub const LOAD_WORD: &str = "APPLOAD";

/// The code of a question that the user ended with Escape, and the text routines compare.
const CANCELLED: &str = "lisp.cancelled";
const CANCELLED_TEXT: &str = "Function cancelled";

/// The longest line of a routine's output that the history keeps, in characters.
const MAX_PRINTED: usize = 2000;

/// The limits of `initget`.
const NOT_NOTHING: i64 = 1;
const NOT_ZERO: i64 = 2;
const NOT_NEGATIVE: i64 = 4;
const ANY_TEXT: i64 = 128;

const QUESTION: Message = Message {
    message_id: "db-routine-question",
};
const QUESTION_EMPTY: Message = Message {
    message_id: "db-routine-question-empty",
};
const OBJECTS: Message = Message {
    message_id: "db-cmd-modify-objects",
};
const FILE: Message = Message {
    message_id: "db-routine-file-prompt",
};
const PRINTED: Message = Message {
    message_id: "db-routine-printed",
};
const LOADED: Message = Message {
    message_id: "db-routine-loaded",
};
const NOT_LOADED: Message = Message {
    message_id: "db-routine-not-loaded",
};
const DEFINED: Message = Message {
    message_id: "db-routine-defined",
};
const ENDED: Message = Message {
    message_id: "db-routine-ended",
};

/// What the process of the routines sent.
#[derive(Debug)]
pub enum Received {
    /// One line.
    Line(Vec<u8>),
    /// Nothing in the time given.
    Nothing,
    /// The process ended.
    Ended,
}

/// The process that runs the routines of one drawing. Dropping it ends the process.
pub trait RoutineProcess: Send {
    /// Sends one line.
    ///
    /// # Errors
    ///
    /// When the process is gone.
    fn send(&mut self, line: &str) -> std::io::Result<()>;

    /// The next line, waiting for it no longer than `wait`.
    fn receive(&mut self, wait: Duration) -> Received;
}

/// Starts a process that runs `draftbuilder_lisp::host::run`.
pub type StartRoutines = Arc<dyn Fn() -> std::io::Result<Box<dyn RoutineProcess>> + Send + Sync>;

/// A text to run.
#[derive(Debug, Clone)]
struct Source {
    name: String,
    text: String,
    /// Whether the value is shown.
    show: bool,
    /// Whether it is a file the user loads.
    loads: bool,
    /// The folder of the files it names without one.
    folder: Option<PathBuf>,
}

/// The parameters of `input.get`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Question {
    kind: String,
    prompt: String,
    base: Option<[f64; 2]>,
    bits: i64,
    keywords: String,
    spaces: bool,
}

/// What the running routine waits for.
#[derive(Debug)]
enum Waiting {
    /// The answer to a question.
    Question { id: Value, question: Question },
    /// The next answer of its command, which had `answers` of them.
    Pause { id: Value, answers: usize },
}

/// A text that runs.
struct Running {
    source: Source,
    run: Run,
    waiting: Option<Waiting>,
    /// Whether Escape has asked the routine to end.
    interrupted: bool,
    /// Whether a command of a pause ran to its end.
    ran: bool,
}

/// The routines of one drawing.
#[derive(Default)]
pub(super) struct Routines {
    start: Option<StartRoutines>,
    process: Option<Box<dyn RoutineProcess>>,
    running: Option<Running>,
    /// The commands the routines defined, in capitals.
    commands: Vec<String>,
    /// The output that has no end of line yet.
    unfinished: String,
    /// The command of a routine that Enter runs again.
    last: Option<Source>,
    /// The files to load when the drawing opens, the next one first.
    startup: VecDeque<String>,
    /// The question for a file that the window has not been told about.
    asks_file: Option<&'static str>,
}

/// A question, whose values are given at the start, and its answer in meters and radians.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub(super) struct AskParams {
    /// The kind of the question.
    kind: String,
    /// Its text.
    prompt: String,
    /// The key of its prompt.
    key: String,
    /// A point.
    point: Option<[f64; 2]>,
    /// A distance or an angle.
    number: Option<f64>,
    /// An object.
    object: Option<String>,
    /// Objects.
    objects: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LoadParams {
    /// The routine file.
    path: String,
}

/// The value a command returns unchanged.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature of a command's function"
)]
fn same<T>(_: &mut Context<'_>, params: T) -> Result<T> {
    Ok(params)
}

fn ask(state: &PromptState<'_>) -> Result<Step> {
    let field = |name: &str| state.preset.get(name).and_then(Value::as_str);
    let (kind, prompt) = (
        field("kind").unwrap_or_default(),
        field("prompt").unwrap_or_default(),
    );
    if let Some(answer) = state.answers.last() {
        let mut params = json!({});
        match &answer.input {
            PromptInput::Point(p) => params["point"] = json!([p.x, p.y]),
            PromptInput::Distance(n) | PromptInput::Angle(n) => params["number"] = json!(n),
            PromptInput::Pick(id) => params["object"] = json!(id.to_string()),
            PromptInput::Selection(ids) => {
                params["objects"] = ids.iter().map(ToString::to_string).collect();
            }
            _ => {}
        }
        return settings::finish(params);
    }
    let point = Accept::Point {
        dims: PointDims::Two,
    };
    let accept = match kind {
        "point" | "corner" => point.clone(),
        "distance" => Accept::distance(),
        "angle" => Accept::angle(),
        "object" => Accept::Pick { types: Vec::new() },
        "objects" => crate::modify::entity_selection(),
        _ => Accept::text(),
    };
    let message = if kind == "objects" {
        OBJECTS.message_id
    } else if prompt.is_empty() {
        QUESTION_EMPTY.message_id
    } else {
        QUESTION.message_id
    };
    let asked =
        Prompt::new(field("key").unwrap_or("answer"), message, accept).with_arg("text", prompt);
    Ok(Step::Ask(if matches!(kind, "distance" | "angle") {
        asked.or(point)
    } else {
        asked
    }))
}

fn load(state: &PromptState<'_>) -> Result<Step> {
    match state.answers.last().map(|a| &a.input) {
        Some(PromptInput::Text(path)) => settings::finish(json!({"path": path})),
        _ => Ok(Step::Ask(Prompt::new(
            "path",
            FILE.message_id,
            Accept::Text {
                min_chars: 1,
                max_chars: None,
            },
        ))),
    }
}

/// Adds [`LOAD`] and the questions for a file to `registry`, for a window that opens its file window for
/// them. The controller has them already.
///
/// # Errors
///
/// The errors of [`Registry::register`].
pub fn register_load(registry: &mut Registry) -> Result<()> {
    let spec = settings::spec(
        LOAD,
        Message {
            message_id: "db-routine-load-label",
        },
        Message {
            message_id: "db-routine-load-description",
        },
        Permission::FileRead,
        UndoBehavior::NotUndoable,
        load,
        same::<LoadParams>,
    );
    registry.register(spec.with_exposure([Surface::CommandLine]))?;
    for (id, label) in [
        (
            ROUTINE_FILE,
            Message {
                message_id: "db-routine-file-label",
            },
        ),
        (
            ROUTINE_NEW_FILE,
            Message {
                message_id: "db-routine-new-file-label",
            },
        ),
    ] {
        let spec = settings::spec(
            id,
            label,
            Message {
                message_id: "db-routine-ask-description",
            },
            Permission::Read,
            UndoBehavior::NotUndoable,
            ask,
            same::<AskParams>,
        );
        registry.register(spec.with_exposure([Surface::CommandLine]))?;
    }
    Ok(())
}

/// Adds the two commands of this module to the registry of a controller.
///
/// # Errors
///
/// The errors of [`Registry::register`].
pub(super) fn register(registry: &mut Registry) -> Result<()> {
    let spec = settings::spec(
        ASK,
        Message {
            message_id: "db-routine-ask-label",
        },
        Message {
            message_id: "db-routine-ask-description",
        },
        Permission::Read,
        UndoBehavior::NotUndoable,
        ask,
        same::<AskParams>,
    );
    registry.register(spec.with_exposure([Surface::CommandLine]))?;
    register_load(registry)
}

/// The keyword of `list` that `typed` names: the whole word, or at least its capitals from the start.
fn keyword<'a>(list: &'a str, typed: &str) -> Option<&'a str> {
    let typed = typed.trim().to_uppercase();
    if typed.is_empty() {
        return None;
    }
    list.split_whitespace()
        .find(|word| {
            // The older form names the short form after a comma: `LTYPE,LT`.
            let (word, short) = word.split_once(',').unwrap_or((word, ""));
            let capitals = word
                .char_indices()
                .skip_while(|(_, c)| c.is_lowercase())
                .take_while(|(_, c)| !c.is_lowercase())
                .last()
                .map_or(word.len(), |(at, c)| at + c.len_utf8());
            let start = word.find(|c: char| !c.is_lowercase()).unwrap_or(0);
            let shortest = word.get(start..capitals).unwrap_or(word).to_uppercase();
            let whole = word.to_uppercase();
            typed == short.to_uppercase()
                || typed == whole
                || (typed.starts_with(&shortest)
                    && word
                        .get(start..)
                        .is_some_and(|w| w.to_uppercase().starts_with(&typed)))
        })
        .map(|word| word.split_once(',').map_or(word, |(word, _)| word))
}

impl Question {
    /// The command that asks for a file, when the question does.
    fn file(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "file" => Some(ROUTINE_FILE),
            "new_file" => Some(ROUTINE_NEW_FILE),
            _ => None,
        }
    }

    /// Whether the answer is read by the prompt itself and not from the typed text here.
    fn drawn(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "point" | "corner" | "distance" | "angle" | "object" | "objects"
        )
    }

    fn allows(&self, number: f64) -> bool {
        (self.bits & NOT_ZERO == 0 || number != 0.0)
            && (self.bits & NOT_NEGATIVE == 0 || number >= 0.0)
    }

    /// The answer a typed line gives; `None` when the prompt has to read it.
    fn typed(&self, text: &str) -> Result<Option<Value>> {
        let refused = || Error::new(codes::ROUTINE_ANSWER);
        let trimmed = text.trim();
        if self.kind == "string" {
            let text = if self.spaces { text } else { trimmed };
            return Ok(Some(json!({"text": text})));
        }
        if trimmed.is_empty() {
            return if self.bits & NOT_NOTHING == 0 {
                Ok(Some(Value::Null))
            } else {
                Err(refused())
            };
        }
        if self.file().is_some() {
            return Ok(Some(json!({"text": trimmed})));
        }
        if let Some(word) = keyword(&self.keywords, trimmed) {
            return Ok(Some(json!({"text": word})));
        }
        let number = match self.kind.as_str() {
            "integer" => trimmed
                .parse::<i32>()
                .ok()
                .map(|n| (json!(n), f64::from(n))),
            "real" => trimmed
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(|n| (json!(n), n)),
            _ => None,
        };
        if let Some((number, value)) = number {
            return if self.allows(value) {
                Ok(Some(json!({"number": number})))
            } else {
                Err(refused())
            };
        }
        if self.bits & ANY_TEXT != 0 && (!self.drawn() || trimmed.starts_with(char::is_alphabetic))
        {
            return Ok(Some(json!({"text": trimmed})));
        }
        if self.drawn() {
            Ok(None)
        } else {
            Err(refused())
        }
    }
}

impl Controller {
    /// Tells the controller how to start the process that runs Lisp routines. Without it there are none.
    pub fn set_routines(&mut self, start: StartRoutines) {
        self.routines.start = Some(start);
    }

    /// Whether a routine runs, or waits for the user.
    #[must_use]
    pub fn routine_running(&self) -> bool {
        self.routines.running.is_some()
    }

    /// Whether [`Controller::advance`] has something to do: a routine runs, or one is to be loaded.
    #[must_use]
    pub fn routine_due(&self) -> bool {
        self.routine_running() || !self.routines.startup.is_empty()
    }

    /// Loads the routine files `files`, one after the other, before the user types a command.
    pub fn load_at_start(&mut self, files: impl IntoIterator<Item = String>) {
        self.routines.startup.extend(files);
    }

    /// The command of the question for a file that a routine asked since the last call: the window opens its
    /// file window for it.
    pub fn take_file_question(&mut self) -> Option<&'static str> {
        self.routines.asks_file.take()
    }

    /// Whether the running routine works and does not wait for the user.
    pub(super) fn routine_works(&self) -> bool {
        self.routines
            .running
            .as_ref()
            .is_some_and(|r| r.waiting.is_none())
    }

    fn question(&self) -> Option<&Question> {
        match self.routines.running.as_ref()?.waiting.as_ref()? {
            Waiting::Question { question, .. } => Some(question),
            Waiting::Pause { .. } => None,
        }
    }

    /// The base point of the question that waits, in meters.
    pub(super) fn question_base(&self, document: &Document) -> Option<[f64; 2]> {
        self.question()?.base.and_then(|base| {
            let snapshot = document.snapshot();
            let (x, y) = ucs::plane_transform(&snapshot)
                .ok()?
                .apply(base[0], base[1]);
            let scale = meters_per_unit(&snapshot);
            Some([x * scale, y * scale])
        })
    }

    /// Whether the typed line belongs to the routines: an expression in parentheses, `!` with a variable,
    /// the word that loads a file, a routine file after `SCRIPT`, or a command that a routine defined.
    /// It is started then.
    pub(super) fn submit_routine(
        &mut self,
        document: &Document,
        text: &str,
        errors: &mut Vec<ErrorOut>,
    ) -> bool {
        let text = text.trim();
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let file = rest.trim().trim_matches('"');
        if word.eq_ignore_ascii_case(LOAD_WORD) {
            if file.is_empty() {
                let started = self.with_line(document, |line, target| {
                    line.start(target, LOAD, Map::new())
                });
                self.settle(document, started, errors);
            } else {
                let file = self.typed_path(file);
                self.load_routine(document, &file, errors);
            }
            return true;
        }
        if word.eq_ignore_ascii_case(crate::vocabulary::SCRIPT_WORD)
            && script::is_routine(Path::new(file))
        {
            let file = self.typed_path(file);
            self.load_routine(document, &file, errors);
            return true;
        }
        let expression = match text.strip_prefix('!') {
            Some(name) => Some(name.to_owned()),
            None => text.starts_with('(').then(|| text.to_owned()),
        };
        let source = |name: String, text: String, show: bool| Source {
            name,
            text,
            show,
            loads: false,
            folder: None,
        };
        if let Some(expression) = expression {
            let source = source("(...)".to_owned(), expression, true);
            self.start_routine(document, source, errors);
            return true;
        }
        let name = text.to_uppercase();
        // The product's own names come first.
        if !self.routines.commands.contains(&name)
            || self
                .registry
                .resolve(text, &std::collections::BTreeMap::new())
                .is_ok()
        {
            return false;
        }
        let source = source(name.clone(), format!("(C:{name})"), false);
        self.routines.last = Some(source.clone());
        self.start_routine(document, source, errors);
        true
    }

    /// Runs the last command of a routine again, when it ran after every other command.
    pub(super) fn repeat_routine(
        &mut self,
        document: &Document,
        errors: &mut Vec<ErrorOut>,
    ) -> bool {
        let Some(source) = self.routines.last.clone() else {
            return false;
        };
        self.start_routine(document, source, errors);
        true
    }

    /// Another command ran: Enter repeats that one.
    pub(super) fn forget_routine(&mut self) {
        self.routines.last = None;
    }

    /// Loads the routine file `file`.
    pub(super) fn load_routine(
        &mut self,
        document: &Document,
        file: &str,
        errors: &mut Vec<ErrorOut>,
    ) {
        if !self.session.permissions.contains(&Permission::FileRead) {
            let denied = Error::new(arc_command::error::codes::PERMISSION_DENIED);
            errors.push(error_out(&denied.with_detail("permission", "file_read")));
            return;
        }
        // The whole path again: a folder may have spaces in its name.
        self.grant_typed_paths(file);
        let path = Path::new(file);
        let Some(text) = push_result(errors, script::read(&self.session.roots, path)) else {
            self.report(&NOT_LOADED, vec![("name", file.to_owned())]);
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let source = Source {
            name: name.into_owned(),
            text,
            show: false,
            loads: true,
            folder: path.parent().map(Path::to_path_buf),
        };
        self.start_routine(document, source, errors);
    }

    fn start_routine(
        &mut self,
        document: &Document,
        mut source: Source,
        errors: &mut Vec<ErrorOut>,
    ) {
        if self.routine_running() {
            errors.push(error_out(&Error::new(codes::ROUTINE_RUNNING)));
            return;
        }
        if self.routines.process.is_none() {
            let started = match &self.routines.start {
                Some(start) => start(),
                None => Err(std::io::ErrorKind::Unsupported.into()),
            };
            match started {
                Ok(process) => self.routines.process = Some(process),
                Err(error) => {
                    let stopped = Error::new(codes::ROUTINE_STOPPED).with_source(error);
                    errors.push(error_out(&stopped));
                    return;
                }
            }
        }
        if push_result(errors, document.begin_group(source.name.clone()).wait()).is_none() {
            return;
        }
        self.grant_folder();
        source.folder = source.folder.or_else(|| self.folder.clone());
        self.routines.unfinished.clear();
        self.routines.running = Some(Running {
            run: Run::new(source.folder.clone(), self.file.clone()),
            source,
            waiting: None,
            interrupted: false,
            ran: false,
        });
    }

    /// Goes on with the running routine for no longer than `time`. Returns what the window shows, and
    /// whether the routine has more to do now; `None` when no routine runs. A window calls it once for
    /// each frame.
    pub fn advance(&mut self, document: &Document, time: Duration) -> Option<(Outputs, bool)> {
        let mut errors = Vec::new();
        if !self.routine_running() {
            // A command that the user has started comes first.
            if self.line.active().is_some() {
                return None;
            }
            let file = self.routines.startup.pop_front()?;
            self.load_routine(document, &file, &mut errors);
        }
        let end = Instant::now() + time;
        self.take_answer(document, &mut errors);
        while self.routine_works() {
            let left = end.saturating_duration_since(Instant::now());
            let received = match self.routines.process.as_mut() {
                Some(process) => process.receive(left),
                None => Received::Ended,
            };
            match received {
                Received::Nothing => break,
                Received::Line(line) => {
                    if let Err(error) = self.request(document, &line, &mut errors) {
                        self.lose(document, error, &mut errors);
                    }
                }
                Received::Ended => {
                    self.lose(document, Error::new(codes::ROUTINE_STOPPED), &mut errors);
                }
            }
            if left.is_zero() {
                break;
            }
        }
        let more = self.routine_works() || (!self.routine_running() && self.routine_due());
        Some((self.outputs(document, errors), more))
    }

    /// Answers one request of the process.
    fn request(
        &mut self,
        document: &Document,
        line: &[u8],
        errors: &mut Vec<ErrorOut>,
    ) -> Result<()> {
        let stopped = || Error::new(codes::ROUTINE_STOPPED);
        let message: Value = serde_json::from_slice(line).map_err(|e| stopped().with_source(e))?;
        let (method, params) = routine::method_of(&message)?;
        let id = message["id"].clone();
        let seed = self.next_seed();
        let Some(running) = self.routines.running.as_mut() else {
            return Ok(());
        };
        let place = Place {
            document,
            registry: &self.registry,
            seed,
        };
        let reply = running.run.answer(place, &mut self.session, method, params);
        let result = match reply {
            Ok(Reply::Answer(value)) => Ok(value),
            Ok(Reply::Source) => {
                let source = &running.source;
                Ok(json!({"name": source.name, "text": source.text, "show": source.show}))
            }
            Ok(Reply::Print(text)) => {
                self.print(&text);
                Ok(Value::Null)
            }
            Ok(Reply::Pause) => {
                if running.run.engine.line.active().is_none() {
                    return self.respond(&id, Ok(Value::Null));
                }
                std::mem::swap(&mut self.line, &mut running.run.engine.line);
                running.ran = false;
                let answers = self.line.active().map_or(0, |s| s.answers().len());
                running.waiting = Some(Waiting::Pause { id, answers });
                self.flush();
                self.settle(document, Ok(Submitted::Idle), errors);
                return Ok(());
            }
            Ok(Reply::Input(params)) => {
                let question: Question =
                    serde_json::from_value(params).map_err(|e| stopped().with_source(e))?;
                self.flush();
                self.ask(document, id, question, errors);
                return Ok(());
            }
            Ok(Reply::Finish(failure, commands)) => {
                // The process may be gone already; the next text starts another one then.
                let told = self.respond(&id, Ok(Value::Null));
                if told.is_err() {
                    self.routines.process = None;
                }
                self.finish(document, failure, commands, errors);
                return Ok(());
            }
            Err(error) => Err(error),
        };
        self.respond(&id, result)
    }

    fn respond(&mut self, id: &Value, result: Result<Value>) -> Result<()> {
        self.send(&routine::response(id, result))
    }

    fn send(&mut self, line: &str) -> Result<()> {
        let stopped = || Error::new(codes::ROUTINE_STOPPED);
        let process = self.routines.process.as_mut().ok_or_else(stopped)?;
        process.send(line).map_err(|e| stopped().with_source(e))
    }

    /// Asks the user `question` for the request `id`.
    fn ask(
        &mut self,
        document: &Document,
        id: Value,
        question: Question,
        errors: &mut Vec<ErrorOut>,
    ) {
        let mut preset = Map::new();
        preset.insert("kind".to_owned(), json!(question.kind));
        preset.insert("prompt".to_owned(), json!(question.prompt.trim()));
        // Two questions in a row are two prompts, also when they ask the same.
        let file = question.file();
        let key = file.map_or_else(|| format!("answer{}", self.seed), |_| "path".to_owned());
        preset.insert("key".to_owned(), json!(key));
        self.routines.asks_file = file;
        if let Some(running) = self.routines.running.as_mut() {
            running.waiting = Some(Waiting::Question { id, question });
        }
        let started = self.with_line(document, |line, target| {
            line.start(target, file.unwrap_or(ASK), preset)
        });
        self.settle(document, started, errors);
        if let Some(base) = self.question_base(document) {
            let _ = push_result(errors, self.line.set_last_point(Some(point_of(base))));
        }
    }

    /// Takes a typed line as the answer of the question that waits; `false` when there is none, or the
    /// prompt has to read the line.
    pub(super) fn submit_answer(&mut self, text: &str, errors: &mut Vec<ErrorOut>) -> bool {
        let Some(question) = self.question() else {
            return false;
        };
        // Selected objects or a polygon, which Enter ends.
        let gathers =
            !self.gather.ids.is_empty() || matches!(self.gather.shape, Shape::Polygon { .. });
        // A locked field, a waiting modifier and a transparent command are the prompt's.
        if question.drawn()
            && (self.acquire.pending()
                || (text.trim().is_empty() && (self.fields.any_locked() || gathers))
                || text
                    .trim_start()
                    .starts_with(arc_command::TRANSPARENT_PREFIX))
        {
            return false;
        }
        match question.typed(text) {
            Ok(None) => false,
            Ok(Some(answer)) => {
                self.answer_question(answer, errors);
                true
            }
            Err(error) => {
                errors.push(error_out(&error));
                true
            }
        }
    }

    /// Takes what [`ASK`] returned as the answer of the question. A distance or an angle given by a point
    /// is measured from the base point, or asks for a second point.
    pub(super) fn take_question(
        &mut self,
        document: &Document,
        value: &Value,
        errors: &mut Vec<ErrorOut>,
    ) {
        let at = self.click_point;
        self.command_ended();
        let Some(question) = self.question().cloned() else {
            return;
        };
        let snapshot = document.snapshot();
        let scale = meters_per_unit(&snapshot);
        let system = ucs::current(&snapshot);
        let local = |p: [f64; 2]| system.local(p.map(|v| v / scale));
        let point = serde_json::from_value::<[f64; 2]>(value["point"].clone())
            .ok()
            .map(local);
        let number = value["number"].as_f64();
        let measures =
            |question: &Question| question.kind == "distance" || question.kind == "angle";
        let answer = match (point, number) {
            _ if question.kind == "objects" => json!({"objects": value["objects"]}),
            (Some(point), _) if measures(&question) => {
                let Some(base) = question.base else {
                    let next = Question {
                        base: Some(point),
                        ..question
                    };
                    self.ask_again(document, next, errors);
                    return;
                };
                let (dx, dy) = (point[0] - base[0], point[1] - base[1]);
                let measured = if question.kind == "distance" {
                    dx.hypot(dy)
                } else {
                    dy.atan2(dx).rem_euclid(std::f64::consts::TAU)
                };
                json!({"number": measured})
            }
            (Some(point), _) => json!({"point": point}),
            (None, Some(number)) if question.kind == "distance" => {
                json!({"number": number / scale})
            }
            (None, Some(number)) => json!({"number": number}),
            (None, None) => {
                let at = at.map_or([0.0, 0.0], local);
                json!({"object": value["object"], "point": at})
            }
        };
        if !answer["number"].as_f64().is_none_or(|n| question.allows(n)) {
            errors.push(error_out(&Error::new(codes::ROUTINE_ANSWER)));
            self.ask_again(document, question, errors);
            return;
        }
        self.answer_question(answer, errors);
    }

    fn ask_again(&mut self, document: &Document, question: Question, errors: &mut Vec<ErrorOut>) {
        let waiting = self
            .routines
            .running
            .as_mut()
            .and_then(|r| r.waiting.take());
        if let Some(Waiting::Question { id, .. }) = waiting {
            self.ask(document, id, question, errors);
        }
    }

    /// Sends the answer of the question and ends its prompt.
    fn answer_question(&mut self, answer: Value, errors: &mut Vec<ErrorOut>) {
        self.line.cancel();
        self.command_ended();
        self.window = None;
        let waiting = self
            .routines
            .running
            .as_mut()
            .and_then(|r| r.waiting.take());
        if let Some(Waiting::Question { id, .. }) = waiting {
            // A process that is gone is found by the next step.
            let _ = push_result(errors, self.respond(&id, Ok(answer)));
        }
    }

    /// Escape while the routine waits for the answer of a question, or works. A second Escape while it
    /// works ends its process.
    pub(super) fn escape_routine(
        &mut self,
        document: &Document,
        errors: &mut Vec<ErrorOut>,
    ) -> bool {
        if self.question().is_some() {
            self.line.cancel();
            self.command_ended();
            return true;
        }
        let Some(running) = self
            .routines
            .running
            .as_mut()
            .filter(|r| r.waiting.is_none())
        else {
            return false;
        };
        let again = std::mem::replace(&mut running.interrupted, true);
        let interrupt = json!({"jsonrpc": "2.0", "method": "routine.interrupt"}).to_string();
        if again || self.send(&interrupt).is_err() {
            self.lose(document, Error::new(codes::ROUTINE_STOPPED), errors);
        }
        true
    }

    /// A command of a pause ran to its end.
    pub(super) fn pause_ran(&mut self) {
        if let Some(running) = self.routines.running.as_mut() {
            running.ran = true;
        }
    }

    /// Lets the routine go on when the user gave the answer it waits for, or ended the prompt.
    fn take_answer(&mut self, document: &Document, errors: &mut Vec<ErrorOut>) {
        let given = self.answers();
        let active = self.line.active().is_some();
        let Some(running) = self.routines.running.as_mut() else {
            return;
        };
        let done = match &running.waiting {
            None => return,
            Some(Waiting::Question { .. }) => !active,
            Some(Waiting::Pause { answers, .. }) => !active || given != *answers,
        };
        if !done {
            return;
        }
        let cancelled =
            || json!({"code": -32000, "message": CANCELLED_TEXT, "data": {"code": CANCELLED}});
        let (id, error) = match running.waiting.take() {
            // The file window without a file: the routine goes on without one.
            Some(Waiting::Question { id, question }) if question.file().is_some() => (id, None),
            Some(Waiting::Question { id, .. }) => (id, Some(cancelled())),
            Some(Waiting::Pause { id, .. }) => {
                std::mem::swap(&mut self.line, &mut running.run.engine.line);
                (id, (!active && !running.ran).then(cancelled))
            }
            None => return,
        };
        self.command_ended();
        self.window = None;
        let line = match error {
            Some(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}).to_string(),
            None => routine::response(&id, Ok(Value::Null)),
        };
        if let Err(error) = self.send(&line) {
            self.lose(document, error, errors);
        }
    }

    /// The process is gone or cannot be used: ends it, and takes back what the routine changed.
    fn lose(&mut self, document: &Document, error: Error, errors: &mut Vec<ErrorOut>) {
        self.routines.process = None;
        self.routines.commands.clear();
        self.routines.last = None;
        if self.routines.running.take().is_some() {
            self.flush();
            errors.push(error_out(&routine::take_back(document, error)));
        }
    }

    /// The text ran to its end, or failed.
    fn finish(
        &mut self,
        document: &Document,
        failure: Option<(String, String)>,
        commands: Vec<String>,
        errors: &mut Vec<ErrorOut>,
    ) {
        self.flush();
        let Some(running) = self.routines.running.take() else {
            return;
        };
        let new: Vec<&str> = commands
            .iter()
            .filter(|name| !self.routines.commands.contains(name))
            .map(String::as_str)
            .collect();
        if !new.is_empty() {
            let names = new.join(", ");
            self.report(&DEFINED, vec![("commands", names)]);
        }
        self.routines.commands = commands;
        match failure {
            Some((code, text)) if code != CANCELLED => {
                let error = routine::take_back(document, routine::failed(code, text));
                errors.push(error_out(&error));
                return;
            }
            Some(_) => self.report(&ENDED, vec![("name", running.source.name)]),
            // A command the routine left at its prompt is the user's now, as a step of its own.
            None => {
                self.line = running.run.engine.line;
                if running.source.loads {
                    self.report(&LOADED, vec![("name", running.source.name)]);
                }
            }
        }
        let _ = push_result(errors, document.end_group().wait());
        if self.line.active().is_some() {
            self.settle(document, Ok(Submitted::Idle), errors);
        }
    }

    /// The document closes: ends the process and the undo group of a running routine. Returns whether one
    /// ran.
    pub(super) fn close_routines(&mut self, document: &Document) -> bool {
        self.routines.process = None;
        let ran = self.routines.running.take().is_some();
        if ran {
            self.line.cancel();
            self.command_ended();
            let _ = document.end_group().wait();
        }
        ran
    }

    fn report(&mut self, message: &Message, args: Vec<(&'static str, String)>) {
        self.history.push(HistoryLine {
            role: LineRole::Report,
            text: message.message_id.to_owned(),
            args,
        });
    }

    /// Shows the output of a routine, a line of the history for each line that is complete.
    fn print(&mut self, text: &str) {
        let before = std::mem::take(&mut self.routines.unfinished);
        let all = before + text;
        let (lines, rest) = all.rsplit_once('\n').unwrap_or(("", &all));
        for line in lines.split('\n') {
            self.print_line(line);
        }
        self.routines.unfinished = rest.chars().take(MAX_PRINTED).collect();
    }

    /// Shows the output that has no end of line.
    fn flush(&mut self) {
        let line = std::mem::take(&mut self.routines.unfinished);
        self.print_line(&line);
    }

    fn print_line(&mut self, line: &str) {
        let line = line.trim_end();
        if !line.is_empty() {
            let shown = line.chars().take(MAX_PRINTED).collect();
            self.report(&PRINTED, vec![("text", shown)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keyword;

    #[test]
    fn a_keyword_is_typed_whole_or_from_its_capitals() {
        let list = "Yes No eXit LType LTScale LAYER,LA";
        for (typed, found) in [
            ("y", Some("Yes")),
            ("YE", Some("Yes")),
            ("no", Some("No")),
            ("x", Some("eXit")),
            ("exit", Some("eXit")),
            ("e", None),
            ("l", None),
            ("lt", Some("LType")),
            ("lts", Some("LTScale")),
            ("la", Some("LAYER")),
            ("yesterday", None),
            ("", None),
        ] {
            assert_eq!(keyword(list, typed), found, "{typed}");
        }
    }
}
