//! Lisp routines in the window: loading a file, the commands it defines, its questions, pauses, Escape
//! and the undo step. The routines run in a thread that speaks the messages of the process.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use arc_command::Permission;
use draftbuilder_commands::interaction::{
    Controller, CrossingPicker, Event, LineRole, Outputs, ROUTINE_NEW_FILE, Received,
    RoutineProcess,
};
use serde_json::json;

use common::{Env, lines};

struct Host {
    input: PipeWriter,
    lines: Receiver<Vec<u8>>,
}

impl RoutineProcess for Host {
    fn send(&mut self, line: &str) -> std::io::Result<()> {
        writeln!(self.input, "{line}")
    }

    fn receive(&mut self, wait: Duration) -> Received {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Received::Line(line),
            Err(RecvTimeoutError::Timeout) => Received::Nothing,
            Err(RecvTimeoutError::Disconnected) => Received::Ended,
        }
    }
}

fn start() -> std::io::Result<Box<dyn RoutineProcess>> {
    let (requests, output) = std::io::pipe()?;
    let (answers, input) = std::io::pipe()?;
    std::thread::spawn(move || draftbuilder_lisp::host::run(BufReader::new(answers), output));
    let (sender, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(requests).split(b'\n').map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    Ok(Box::new(Host { input, lines }))
}

struct Window {
    env: Env,
    controller: Controller,
    /// The errors since they were last taken.
    errors: Vec<String>,
}

impl Window {
    /// A drawing in millimeters.
    fn new() -> Self {
        let mut env = Env::new();
        env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
        let mut controller = Controller::new().unwrap();
        controller.set_routines(Arc::new(start));
        controller.set_permissions(&BTreeSet::from([
            Permission::Read,
            Permission::Edit,
            Permission::FileRead,
        ]));
        controller.set_file(Some(&env.dir.join("plan.dxf")));
        Self {
            env,
            controller,
            errors: Vec::new(),
        }
    }

    fn note(&mut self, out: Outputs) -> Outputs {
        self.errors.extend(out.errors.iter().map(|e| {
            e.arguments
                .iter()
                .fold(e.code.to_owned(), |all, (_, value)| {
                    format!("{all} {value:?}")
                })
        }));
        out
    }

    /// Sends an event and lets a routine run until it ends or waits.
    fn send(&mut self, event: Event) -> Outputs {
        let mut out = self
            .controller
            .handle(&self.env.document, event, &CrossingPicker);
        out = self.note(out);
        let end = Instant::now() + Duration::from_secs(20);
        while let Some((next, more)) = self
            .controller
            .advance(&self.env.document, Duration::from_millis(5))
        {
            out = self.note(next);
            if !more {
                break;
            }
            assert!(Instant::now() < end, "the routine does not end");
        }
        out
    }

    fn submit(&mut self, text: &str) -> Outputs {
        self.send(Event::Submit(text.to_owned()))
    }

    /// A click at a point in millimeters.
    fn click(&mut self, x: f64, y: f64) -> Outputs {
        self.send(Event::Click {
            at: [x / 1000.0, y / 1000.0],
            aperture: 0.0005,
        })
    }

    fn load(&mut self, name: &str, text: impl AsRef<[u8]>) -> Outputs {
        std::fs::write(self.env.dir.join(name), text).unwrap();
        self.submit(&format!("APPLOAD {name}"))
    }

    fn errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }

    fn segments(&self) -> Vec<([f64; 2], [f64; 2])> {
        lines(&self.env.document.snapshot())
            .into_iter()
            .map(|(_, start, end)| (start.map(round), end.map(round)))
            .collect()
    }
}

fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// The last history line as its text and arguments.
fn last(out: &Outputs) -> String {
    let line = out
        .history
        .iter()
        .rfind(|line| line.role != LineRole::Input)
        .unwrap();
    line.args.iter().fold(line.text.clone(), |all, (_, value)| {
        format!("{all} {value}")
    })
}

/// The text of the question that waits.
fn question(out: &Outputs, window: &Window) -> String {
    assert!(out.prompt.is_some(), "{:?}", out.errors);
    window.controller.active_prompt().unwrap().message.args["text"].clone()
}

#[test]
fn an_expression_shows_its_value_and_what_it_defined_stays() {
    let mut w = Window::new();
    assert_eq!(last(&w.submit("(setq a (+ 1 2))")), "db-routine-printed 3");
    assert_eq!(last(&w.submit("!a")), "db-routine-printed 3");
    assert_eq!(
        last(&w.submit("(progn (princ \"\\none\\ntwo\") (princ))")),
        "db-routine-printed two"
    );
    assert!(w.errors().is_empty());
    let steps = w.controller.undo_steps(&w.env.document, 10).unwrap();
    assert_eq!(steps.undo.len(), 1, "a run without a change is no step");
    w.submit("(car 5)");
    let errors = w.errors();
    assert!(errors[0].starts_with("db.cmd.routine_failed"), "{errors:?}");
}

#[test]
fn a_loaded_command_asks_for_points_and_draws_one_undo_step() {
    let mut w = Window::new();
    // In the Turkish code page, as older files are.
    let out = w.load(
        "cross.lsp",
        [
            b"; \xddki \xe7izgi\n(defun c:cross (/ p q d)
              (setq p (getpoint \"\\nFirst: \") q (getpoint p \"\\nSecond: \") d (getdist p \"\\nLength: \"))
              (command \"LINE\" p q \"\") (command \"LINE\" p (list (+ (car p) d) (cadr p)) \"\") (princ))"
                .as_slice(),
        ]
        .concat(),
    );
    assert_eq!(last(&out), "db-routine-loaded cross.lsp");
    assert_eq!(w.errors(), [""; 0]);

    let out = w.submit("cross");
    assert_eq!(question(&out, &w), "First:");
    w.click(10.0, 20.0);
    // Relative to the base point; the rubber line starts there.
    let out = w.send(Event::Move {
        at: [0.03, 0.02],
        aperture: 0.0005,
    });
    let band = out.band.unwrap().base;
    assert_eq!(band.map(round), [0.01, 0.02]);
    let out = w.submit("@5,0");
    assert_eq!(question(&out, &w), "Length:");
    let out = w.submit("7.5");
    assert_eq!(w.errors(), [""; 0]);
    assert!(out.prompt.is_none());
    let drawn = [([10.0, 20.0], [15.0, 20.0]), ([10.0, 20.0], [17.5, 20.0])];
    assert_eq!(w.segments(), drawn);

    // Enter runs it again, and one undo takes back both lines.
    let out = w.submit("");
    assert_eq!(question(&out, &w), "First:");
    w.click(0.0, 0.0);
    w.submit("0,5");
    // A distance shown with the pointer.
    w.click(0.0, 9.0);
    assert_eq!(w.segments().len(), 4);
    assert!(w.segments().contains(&([0.0, 0.0], [9.0, 0.0])));
    w.send(Event::Undo);
    assert_eq!(w.segments(), drawn);

    // After another command Enter repeats that one.
    w.submit("LINE");
    w.submit("0,0");
    w.submit("1,1");
    w.submit("");
    w.submit("");
    assert_eq!(w.controller.active_command(), Some("LINE"));
}

#[test]
fn numbers_texts_and_keywords_follow_the_limits() {
    let mut w = Window::new();
    w.submit(
        "(progn (initget 7) (setq n (getint \"Count: \")) (initget \"Yes No\")
          (setq k (getkword \"Sure? \")) (setq s (getstring t \"Name: \")) (setq r (getreal))
          (setq a (getangle \"Angle: \")) (setq e (entsel \"Object: \")) (setq d (getdist)))",
    );
    for refused in ["", "0", "-2", "x"] {
        w.submit(refused);
        assert_eq!(w.errors(), ["db.cmd.routine_answer"], "{refused}");
    }
    w.submit("3");
    w.submit("maybe");
    assert_eq!(w.errors(), ["db.cmd.routine_answer"]);
    w.submit("y");
    w.submit("two words");
    w.submit("");
    w.submit("90");
    w.submit("");
    // A distance by two points.
    w.click(0.0, 0.0);
    let out = w.click(30.0, 40.0);
    assert_eq!(last(&out), "db-routine-printed 50.0");
    let out = w.submit("(list n k s r (rtos a 2 4) e)");
    assert_eq!(
        last(&out),
        "db-routine-printed (3 \"Yes\" \"two words\" nil \"1.5708\" nil)"
    );
    assert_eq!(w.errors(), [""; 0]);
}

#[test]
fn an_object_is_picked_and_given_to_a_command() {
    let mut w = Window::new();
    w.submit("(command \"LINE\" '(0 0) '(10 0) \"\")");
    w.submit("(command \"LINE\" '(0 5) '(10 5) \"\")");
    w.submit("(command \"ERASE\" (car (entsel)) \"\")");
    w.click(5.0, 5.0);
    assert_eq!(w.errors(), [""; 0]);
    assert_eq!(w.segments(), [([0.0, 0.0], [10.0, 0.0])]);
}

#[test]
fn the_user_selects_objects_until_enter() {
    let mut w = Window::new();
    for y in [0, 5, 10] {
        w.submit(&format!("(command \"LINE\" '(0 {y}) '(10 {y}) \"\")"));
    }
    w.submit("(setq s (ssget '((8 . \"0\"))))");
    assert!(w.controller.routine_running());
    w.click(5.0, 0.0);
    w.click(5.0, 10.0);
    assert!(w.controller.routine_running());
    w.submit("");
    assert!(!w.controller.routine_running());
    w.submit("(command \"ERASE\" s \"\")");
    assert_eq!(w.errors(), [""; 0]);
    assert_eq!(w.segments(), [([0.0, 5.0], [10.0, 5.0])]);
    // Enter without an object.
    w.submit("(setq s (ssget))");
    let out = w.submit("");
    assert_eq!(last(&out), "db-routine-printed nil");
    // By a method that is typed.
    w.submit("(sslength (ssget))");
    w.submit("all");
    let out = w.submit("");
    assert_eq!(last(&out), "db-routine-printed 1");
    assert_eq!(w.errors(), [""; 0]);
}

#[test]
fn a_pause_gives_the_command_to_the_user_for_one_answer() {
    let mut w = Window::new();
    w.submit("(progn (command \"LINE\" '(0 0) pause '(20 0) \"\") (princ \"done\") (princ))");
    assert_eq!(w.controller.active_command(), Some("LINE"));
    let out = w.click(10.0, 10.0);
    assert_eq!(last(&out), "db-routine-printed done");
    assert_eq!(w.errors(), [""; 0]);
    assert_eq!(
        w.segments(),
        [([0.0, 0.0], [10.0, 10.0]), ([10.0, 10.0], [20.0, 0.0])]
    );

    // A command left at its prompt is the user's.
    w.submit("(command \"LINE\" '(5 5))");
    assert!(!w.controller.routine_running());
    w.submit("6,6");
    w.submit("");
    assert_eq!(w.segments().len(), 3);
    assert_eq!(w.errors(), [""; 0]);
}

#[test]
fn escape_at_a_question_keeps_the_work_and_a_failure_takes_it_back() {
    let mut w = Window::new();
    w.load(
        "chain.lsp",
        "(defun *error* (m) (princ m))
         (defun c:chain (/ p) (setq p '(0 0))
           (while t (command \"LINE\" p (setq p (getpoint p \"Next: \")) \"\")))",
    );
    w.submit("CHAIN");
    w.submit("1,0");
    w.submit("2,0");
    let out = w.send(Event::Escape);
    assert!(!w.controller.routine_running());
    assert_eq!(last(&out), "db-routine-ended CHAIN");
    assert!(
        out.history
            .iter()
            .any(|l| l.args.iter().any(|a| a.1 == "Function cancelled"))
    );
    assert_eq!(w.segments().len(), 2);
    assert_eq!(w.errors(), [""; 0]);

    w.submit("(progn (command \"LINE\" '(0 9) '(9 9) \"\") (car 5))");
    assert_eq!(w.segments().len(), 2);
    assert_eq!(w.errors().len(), 1);
}

#[test]
fn a_routine_that_never_ends_is_stopped_and_the_window_stays_usable() {
    let mut w = Window::new();
    w.submit("(defun c:keep () 5)");
    // Without waiting for the end.
    let text = "(progn (command \"LINE\" '(0 0) '(9 9) \"\") (while t))".to_owned();
    let step = |w: &mut Window, event: Event| {
        let out = w.controller.handle(&w.env.document, event, &CrossingPicker);
        w.note(out);
        let (out, more) = w
            .controller
            .advance(&w.env.document, Duration::from_millis(200))
            .unwrap();
        w.note(out);
        more
    };
    assert!(step(&mut w, Event::Submit(text)));
    assert!(step(&mut w, Event::Submit("LINE".to_owned())));
    assert_eq!(w.errors(), ["db.cmd.routine_running"]);
    // The window sends Escape only while there is something to end.
    assert!(w.controller.busy());
    assert!(step(&mut w, Event::Redo));
    assert_eq!(w.errors(), ["db.cmd.routine_running"]);
    w.send(Event::Escape);
    let errors = w.errors();
    assert!(errors[0].starts_with("db.cmd.routine_failed"), "{errors:?}");
    assert!(w.segments().is_empty());
    // What was defined before is still there.
    assert_eq!(last(&w.submit("(c:keep)")), "db-routine-printed 5");

    // One that catches every error loses its process at the second Escape.
    let text = "(while t (vl-catch-all-apply '(lambda () (while t))))".to_owned();
    assert!(step(&mut w, Event::Submit(text)));
    assert!(step(&mut w, Event::Escape));
    w.send(Event::Escape);
    assert_eq!(w.errors(), ["db.cmd.routine_stopped"]);
    assert_eq!(last(&w.submit("(+ 2 2)")), "db-routine-printed 4");
}

#[test]
fn closing_the_drawing_ends_a_waiting_routine() {
    let mut w = Window::new();
    w.submit("(progn (command \"LINE\" '(0 0) '(9 9) \"\") (getpoint))");
    assert!(w.controller.routine_running());
    assert_eq!(w.controller.close_groups(&w.env.document), 1);
    assert_eq!(w.segments().len(), 1);
    w.send(Event::Undo);
    assert!(w.segments().is_empty());
}

#[test]
fn routines_load_when_the_drawing_opens_and_a_file_is_chosen() {
    let mut w = Window::new();
    let folder = w.env.dir.clone();
    std::fs::write(
        folder.join("tools.lsp"),
        "(defun c:points (/ f) (setq f (getfiled \"Points\" \"\" \"txt\" 1))
           (if f (progn (setq f (open f \"w\")) (write-line (getvar \"DWGNAME\") f) (close f)))
           (prin1 (if f (getvar \"DWGPREFIX\"))) (princ))",
    )
    .unwrap();
    let at = |name: &str| folder.join(name).to_string_lossy().into_owned();
    w.controller.set_permissions(&BTreeSet::from([
        Permission::Read,
        Permission::Edit,
        Permission::FileRead,
        Permission::FileWrite,
    ]));
    w.controller
        .load_at_start([at("none.lsp"), at("tools.lsp")]);
    assert!(w.controller.routine_due());
    let out = w.send(Event::Undo);
    assert!(!w.controller.routine_due());
    assert_eq!(w.errors(), ["cmd.path.not_found"]);
    assert_eq!(last(&out), "db-routine-loaded tools.lsp");

    w.submit("POINTS");
    assert_eq!(w.controller.take_file_question(), Some(ROUTINE_NEW_FILE));
    assert_eq!(w.controller.file_prompt(), Some(ROUTINE_NEW_FILE));
    let out = w.submit("points");
    assert_eq!(w.errors(), [""; 0]);
    assert!(last(&out).starts_with("db-routine-printed \""));
    let written = std::fs::read_to_string(folder.join("points.txt")).unwrap();
    assert_eq!(written, "plan.dxf\n");

    // Escape instead of a file.
    w.submit("POINTS");
    let out = w.send(Event::Escape);
    assert_eq!(last(&out), "db-routine-printed nil");
    assert_eq!(w.errors(), [""; 0]);
}
