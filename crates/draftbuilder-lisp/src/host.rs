//! The other end of a routine: what the interpreter asks for, and the loop of the process that runs
//! it.
//!
//! The process writes one request in a line of standard output and reads one answer in a line of
//! standard input, in the message form of the automation protocol (JSON-RPC 2.0). Its requests are:
//!
//! | Method | Parameters | Answer |
//! |---|---|---|
//! | `routine.source` | `path`, absent for the routine itself | `name`, `text` |
//! | `routine.print` | `text` | `null` |
//! | `routine.finish` | `failure`: `null`, or `code` and `text` | `null` |
//! | `command.prompt` | `text`, one answer of the command line | `null` |
//! | `command.cancel` | none | `null` |
//! | `settings.get` | `name` | `value`, or `null` for a setting that does not exist |
//! | `settings.set` | `name`, `text` | whether the setting exists |
//!
//! The process opens no file itself: it asks for the text of a routine, and the application reads it
//! through the folders the user granted.

use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use serde_json::{Value as Json, json};

use crate::error::{DRAWING, Error, Kind, Result, STOPPED};
use crate::eval::{Interpreter, STACK_BYTES};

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
}

/// The application at the other end of two streams.
struct Remote<W> {
    answers: Receiver<String>,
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
        let line = self.answers.recv().map_err(|_| gone())?;
        let mut answer: Json = serde_json::from_str(&line).map_err(|_| gone())?;
        if answer["id"] != self.last {
            return Err(gone());
        }
        if let Some(error) = answer.get("error") {
            let text = error["message"].as_str().unwrap_or_default();
            return Err(Error::new(DRAWING, text));
        }
        Ok(answer["result"].take())
    }
}

impl<W: Write> Host for Remote<W> {
    fn print(&mut self, text: &str) -> Result<()> {
        self.ask("routine.print", &json!({"text": text}))
            .map(|_| ())
    }

    fn source(&mut self, path: &str) -> Result<String> {
        let mut answer = self.ask("routine.source", &json!({"path": path}))?;
        match answer["text"].take() {
            Json::String(text) => Ok(text),
            _ => Err(gone()),
        }
    }

    fn command(&mut self, text: &str) -> Result<()> {
        self.ask("command.prompt", &json!({"text": text}))
            .map(|_| ())
    }

    fn cancel(&mut self) -> Result<()> {
        self.ask("command.cancel", &json!({})).map(|_| ())
    }

    fn setting(&mut self, name: &str) -> Result<Option<Json>> {
        let mut answer = self.ask("settings.get", &json!({"name": name}))?;
        Ok((!answer.is_null()).then(|| answer["value"].take()))
    }

    fn set_setting(&mut self, name: &str, text: &str) -> Result<bool> {
        let answer = self.ask("settings.set", &json!({"name": name, "text": text}))?;
        Ok(answer == true)
    }
}

/// Runs the routine the application sends and tells it how the routine ended.
fn routine<W: Write>(remote: &mut Remote<W>, stop: Arc<AtomicBool>) -> Result<()> {
    let source = remote.ask("routine.source", &json!({}))?;
    let name = source["name"].as_str().unwrap_or_default();
    let text = source["text"].as_str().ok_or_else(gone)?;
    let ran = Interpreter::new(remote, stop)?.load(name, text);
    let failure = match ran {
        Err(error) if error.kind != Kind::Exit => {
            json!({"code": error.code, "text": error.text})
        }
        _ => Json::Null,
    };
    remote
        .ask("routine.finish", &json!({"failure": failure}))
        .map(|_| ())
}

/// The program of the routine process: runs one routine for the application at the other end of
/// `input` and `output`. When `input` ends, the application is gone and the routine is stopped.
/// Returns whether the end of the routine was told.
pub fn run<R, W>(input: R, output: W) -> bool
where
    R: BufRead + Send + 'static,
    W: Write + Send,
{
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, answers) = channel();
    let ended = Arc::clone(&stop);
    let reader = std::thread::Builder::new().spawn(move || {
        for line in input.lines() {
            let Ok(line) = line else { break };
            if sender.send(line).is_err() {
                break;
            }
        }
        ended.store(true, Ordering::Relaxed);
    });
    if reader.is_err() {
        return false;
    }
    let mut remote = Remote {
        answers,
        output,
        last: 0,
    };
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || routine(&mut remote, stop).is_ok())
            .is_ok_and(|thread| thread.join().unwrap_or(false))
    })
}
