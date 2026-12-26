//! Lisp routines run by the CLI as the binary: the changes of a routine that ends well, none of one
//! that fails, never ends well or reaches outside its folders.

#![allow(clippy::unwrap_used, reason = "test code")]

mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::Harness;
use serde_json::Value;

/// Runs the routine `text` on a new package in `folder` and returns the output and the report.
fn run(folder: &Path, text: &str, extra: &[&str]) -> (Output, Value) {
    let root = folder.to_str().unwrap();
    std::fs::write(folder.join("r.lsp"), text).unwrap();
    let file = |name: &str| folder.join(name).to_str().unwrap().to_owned();
    let output = Command::new(env!("CARGO_BIN_EXE_draftbuilder-cli"))
        .args(["script", &file("a.draftb"), "--script", &file("r.lsp")])
        .args(["--create", "--save", "--allow-edit"])
        .args(["--read-root", root, "--write-root", root])
        .args(extra)
        .output()
        .unwrap();
    let report = serde_json::from_slice(&output.stdout).unwrap();
    (output, report)
}

/// The number of the objects of each kind in the DXF file the routine saved.
fn count(folder: &Path, kind: &str) -> usize {
    let text = std::fs::read_to_string(folder.join("out.dxf")).unwrap();
    text.lines().filter(|line| *line == kind).count()
}

/// The part every routine starts with: a new drawing.
const NEW: &str = "(command \"NEW\")\n";

/// Saves the drawing beside the package.
fn save(folder: &Path) -> String {
    let path = folder.join("out.dxf").to_str().unwrap().replace('\\', "/");
    format!("\n(command \"SAVE\" \"{path}\")")
}

#[test]
fn a_routine_draws_with_the_commands_of_the_drawing() {
    let harness = Harness::new();
    let folder = harness.dir.as_path();
    let text = format!(
        "{NEW}(defun c:holes (n / old i)
           (setq old (getvar \"CMDECHO\") i 0)
           (setvar \"CMDECHO\" 0)
           (command \"_.UNDO\" \"_Begin\")
           (repeat n
             (command \"_.CIRCLE\" (list (* 10.0 i) 0.0 0.0) 2.5)
             (setq i (1+ i)))
           (command \"_.LINE\" '(0 5) '(30 5) '(30 20) \"_C\")
           (command \"_.UNDO\" \"_End\")
           (setvar \"CMDECHO\" old)
           (princ (strcat (itoa n) \" holes\\n\")))
         (c:holes 4)
         (command \"_.ERASE\" '(2.5 0) \"\"){}",
        save(folder)
    );
    let (output, report) = run(folder, &text, &[]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}{report}");
    assert!(stderr.contains("\"detail\":\"4 holes\""), "{stderr}");
    assert_eq!(count(folder, "CIRCLE"), 3);
    assert_eq!(count(folder, "LINE"), 3);
    assert!(folder.join("a.draftb").exists());
}

#[test]
fn a_routine_that_fails_leaves_nothing() {
    let harness = Harness::new();
    let folder = harness.dir.as_path();
    for (text, reason) in [
        (
            "(command \"CIRCLE\" '(0 0) 5) (nofunction)",
            "no function named NOFUNCTION",
        ),
        ("(command \"CIRCLE\" '(0 0) -5)", "r.lsp, line 2"),
        ("(while t (setq a (cons 1 a)))", "out of memory"),
        ("(load \"/etc/hostname\")", "cmd.path"),
    ] {
        let (output, report) = run(folder, &format!("{NEW}{text}"), &[]);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success(), "{text}");
        assert_eq!(report["failure"]["code"], "db.cmd.routine_failed", "{text}");
        assert!(stderr.contains(reason), "{text}: {stderr}");
        assert!(!folder.join("a.draftb").exists(), "{text}");
    }
    // A command that still waits for an answer is a failure, as it is for a script.
    let (_, report) = run(folder, &format!("{NEW}(command \"LINE\" '(0 0))"), &[]);
    assert_eq!(report["failure"]["code"], "db.cmd.script_pending");
}

#[test]
fn the_changes_of_a_routine_whose_process_ends_early_are_taken_back() {
    let mut harness = Harness::new();
    assert!(harness.run("NEW\n").failure.is_none());
    let objects = |harness: &Harness| harness.document.snapshot().iter().count();
    let before = objects(&harness);
    // The process types a whole circle and is gone.
    let input: String = ["CIRCLE", "0,0", "5"]
        .iter()
        .map(|text| {
            let request = serde_json::json!({
                "id": 1, "method": "command.prompt", "params": {"text": text}
            });
            format!("{request}\n")
        })
        .collect();
    let mut answers = Vec::new();
    let report = draftbuilder_commands::routine::serve(
        &harness.document,
        &harness.registry,
        &mut harness.session,
        ("r.lsp", ""),
        1,
        &mut input.as_bytes(),
        &mut answers,
        &mut |_| {},
    );
    assert_eq!(report.commands[0].created, 1);
    assert_eq!(
        report.failure.unwrap().error.code(),
        "db.cmd.routine_stopped"
    );
    assert_eq!(objects(&harness), before);
}
