//! The other end of a routine: what the interpreter asks for, and the loop of the process that runs
//! it.
//!
//! The process writes one request in a line of standard output and reads one answer in a line of
//! standard input, in the message form of the automation protocol (JSON-RPC 2.0). Its requests are:
//!
//! | Method | Parameters | Answer |
//! |---|---|---|
//! | `routine.source` | `path`, absent for the next text to run | `name`, `text`, `show`: whether to print the value |
//! | `routine.print` | `text` | `null` |
//! | `routine.finish` | `failure`: `null`, or `code` and `text`; `commands`: the names defined as `C:NAME` | `null` |
//! | `command.prompt` | `text`, one answer of the command line | `null` |
//! | `command.pause` | none: the user gives the next answer of the command | `null` |
//! | `command.cancel` | none | `null` |
//! | `input.get` | `kind`, `prompt`, `base`, `bits`, `keywords`, `spaces` | `null` for Enter, or `point`, `number`, `text`, `objects`, or `object` with `point` |
//! | `settings.get` | `name` | `value`, or `null` for a setting that does not exist |
//! | `settings.set` | `name`, `text` | whether the setting exists |
//! | `object.read` | `object`, `extended`: whether to read the extended data | the record, or `null` for an object that is gone |
//! | `object.write` | `object`, `record` | whether the object exists |
//! | `object.make` | `records`: the object, then its vertices or attributes | the new object |
//! | `object.erase` | `object` | whether it was erased |
//! | `object.next` | `object`, absent for the first one | the object after it, or `null` |
//! | `object.last` | none | the object drawn last in the current space, or `null` |
//! | `object.find` | `handle` | the object, or `null` |
//! | `object.select` | `method`; `points` or `objects` as the method needs; `filter`, a list of groups | the objects |
//! | `table.names` | `table`, such as `LAYER` | the names of its definitions |
//! | `table.read` | `table`, `name` | the record, or `null` |
//! | `file.find` | `path` | the whole path of the file, or `null` |
//! | `file.read` | `path` | the text, or `null` for a file that does not exist |
//! | `file.open` | `path`, `append`, `mark`: whether a new file starts with a byte order mark | the number of the file to write, or `null` when its folder does not exist |
//! | `file.write` | `file`, `text` | `null` |
//! | `file.close` | `file` | `null` |
//!
//! A record is `[type, groups]` and a group `[code, value]`, with the codes of a DXF file, a point as one
//! list and angles in radians. An object is named by a text that only the application reads.
//!
//! After `routine.finish` the process asks for the next text, and what was defined stays. The application
//! may send `routine.interrupt` at any time, which ends the text that runs with an error.
//!
//! The process opens no file itself: the application reads and writes files through the folders the user
//! granted. Files that are open for writing are closed when the text ends.

use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use serde_json::{Value as Json, json};

use crate::error::{CANCELLED, DRAWING, Error, Kind, Result, STOPPED};
use crate::eval::{Interpreter, STACK_BYTES, Signal};

/// What a routine asks of the application.
pub trait Host {
    /// Shows `text` to the user.
    ///
    /// # Errors
    /// When the application is gone.
    fn print(&mut self, text: &str) -> Result<()>;

    /// The text of the routine file at `path`.
    ///
    /// # Errors
    /// When the file cannot be read.
    fn source(&mut self, path: &str) -> Result<String>;

    /// Gives `text` to the command line: a command, or the answer to its prompt.
    ///
    /// # Errors
    /// When the command refuses it.
    fn command(&mut self, text: &str) -> Result<()>;

    /// Lets the user give the next answer of the command that waits.
    ///
    /// # Errors
    /// When there is no user, or the user cancels.
    fn pause(&mut self) -> Result<()>;

    /// Asks the user; the request and the answer are those of `input.get`.
    ///
    /// # Errors
    /// When there is no user, or the user cancels.
    fn input(&mut self, request: &Json) -> Result<Json>;

    /// Cancels the command that waits for an answer, if one does.
    ///
    /// # Errors
    /// When the application is gone.
    fn cancel(&mut self) -> Result<()>;

    /// The value of a setting; `None` when there is no such setting.
    ///
    /// # Errors
    /// When the application is gone.
    fn setting(&mut self, name: &str) -> Result<Option<Json>>;

    /// Sets a setting to the value `text` spells; `false` when there is no such setting.
    ///
    /// # Errors
    /// When the setting refuses the value.
    fn set_setting(&mut self, name: &str, text: &str) -> Result<bool>;

    /// Sends one of the `object`, `table` and `file` requests.
    ///
    /// # Errors
    /// When the application refuses it.
    fn request(&mut self, method: &str, params: &Json) -> Result<Json>;
}

/// The application at the other end of two streams.
struct Remote<W> {
    answers: Receiver<Json>,
    output: W,
    last: u64,
}

fn gone() -> Error {
    Error::of_kind(Kind::Fatal, STOPPED, "stopped")
}

impl<W: Write> Remote<W> {
    fn ask(&mut self, method: &str, params: &Json) -> Result<Json> {
        self.last += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params});
        writeln!(self.output, "{request}")
            .and_then(|()| self.output.flush())
            .map_err(|_| gone())?;
        let mut answer = self.answers.recv().map_err(|_| gone())?;
        if answer["id"] != self.last {
            return Err(gone());
        }
        if let Some(error) = answer.get("error") {
            let text = error["message"].as_str().unwrap_or_default();
            let code = match error["data"]["code"].as_str() {
                Some(CANCELLED) => CANCELLED,
                _ => DRAWING,
            };
            return Err(Error::new(code, text));
        }
        Ok(answer["result"].take())
    }
}

impl<W: Write> Host for &RefCell<Remote<W>> {
    fn print(&mut self, text: &str) -> Result<()> {
        self.borrow_mut()
            .ask("routine.print", &json!({"text": text}))
            .map(|_| ())
    }

    fn source(&mut self, path: &str) -> Result<String> {
        let mut answer = self
            .borrow_mut()
            .ask("routine.source", &json!({"path": path}))?;
        match answer["text"].take() {
            Json::String(text) => Ok(text),
            _ => Err(gone()),
        }
    }

    fn command(&mut self, text: &str) -> Result<()> {
        self.borrow_mut()
            .ask("command.prompt", &json!({"text": text}))
            .map(|_| ())
    }

    fn pause(&mut self) -> Result<()> {
        self.borrow_mut()
            .ask("command.pause", &json!({}))
            .map(|_| ())
    }

    fn input(&mut self, request: &Json) -> Result<Json> {
        self.borrow_mut().ask("input.get", request)
    }

    fn cancel(&mut self) -> Result<()> {
        self.borrow_mut()
            .ask("command.cancel", &json!({}))
            .map(|_| ())
    }

    fn setting(&mut self, name: &str) -> Result<Option<Json>> {
        let mut answer = self
            .borrow_mut()
            .ask("settings.get", &json!({"name": name}))?;
        Ok((!answer.is_null()).then(|| answer["value"].take()))
    }

    fn set_setting(&mut self, name: &str, text: &str) -> Result<bool> {
        let answer = self
            .borrow_mut()
            .ask("settings.set", &json!({"name": name, "text": text}))?;
        Ok(answer == true)
    }

    fn request(&mut self, method: &str, params: &Json) -> Result<Json> {
        self.borrow_mut().ask(method, params)
    }
}

/// Runs the texts the application sends, one after the other, and tells it how each ended. Returns when
/// the application is gone, or after an error that leaves the interpreter unusable.
fn routines<W: Write>(remote: Remote<W>, signal: &Arc<Signal>) -> Result<()> {
    let remote = RefCell::new(remote);
    let mut host = &remote;
    let mut interpreter = Interpreter::new(&mut host, Arc::clone(signal))?;
    loop {
        let source = remote.borrow_mut().ask("routine.source", &json!({}))?;
        let name = source["name"].as_str().unwrap_or_default();
        let text = source["text"].as_str().ok_or_else(gone)?;
        signal.clear();
        let mut ran = interpreter.load(name, text);
        if source["show"] == true
            && let Ok(value) = &ran
        {
            let shown = interpreter.print(value, true);
            if !shown.is_empty() {
                let text = format!("\n{shown}\n");
                let told = remote
                    .borrow_mut()
                    .ask("routine.print", &json!({"text": text}));
                ran = told.and(ran);
            }
        }
        let failure = match &ran {
            Err(error) if error.kind != Kind::Exit => {
                json!({"code": error.code, "text": error.text})
            }
            _ => Json::Null,
        };
        let finish = json!({"failure": failure, "commands": interpreter.commands()});
        remote.borrow_mut().ask("routine.finish", &finish)?;
        if matches!(&ran, Err(error) if error.kind == Kind::Fatal) {
            return Ok(());
        }
    }
}

/// The program of the routine process: runs routines for the application at the other end of `input` and
/// `output` until `input` ends. The application is gone then, and a running routine is stopped.
pub fn run<R, W>(input: R, output: W)
where
    R: BufRead + Send + 'static,
    W: Write + Send,
{
    let signal = Arc::new(Signal::default());
    let (sender, answers) = channel();
    let ended = Arc::clone(&signal);
    let reader = std::thread::Builder::new().spawn(move || {
        for line in input.lines() {
            let Some(message) = line
                .ok()
                .and_then(|l| serde_json::from_str::<Json>(&l).ok())
            else {
                break;
            };
            if message["method"] == "routine.interrupt" {
                ended.interrupt();
            } else if sender.send(message).is_err() {
                break;
            }
        }
        ended.stop();
    });
    if reader.is_err() {
        return;
    }
    let remote = Remote {
        answers,
        output,
        last: 0,
    };
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || routines(remote, &signal));
        // How it ended was told to the application, if it is still there.
        let _ = thread.map(|thread| thread.join());
    });
}
