//! The text files of a Lisp routine: what it reads, writes and finds, and what it may not touch.

#![allow(clippy::unwrap_used, reason = "test code")]

mod common;

use std::io::BufReader;

use arc_command::{Permission, Roots, Session, Surface};
use common::Env;
use draftbuilder_commands::routine;

/// Runs `text`, in which `@` stands for the folder of the test, with that folder granted. Returns what it
/// printed or the error of the routine.
fn run(env: &Env, text: &str) -> Result<String, String> {
    let folder = env.dir.to_string_lossy().replace('\\', "/");
    let text = text.replace('@', &format!("{folder}/"));
    let (mut requests, output) = std::io::pipe().unwrap();
    let (answers, mut input) = std::io::pipe().unwrap();
    let process =
        std::thread::spawn(move || draftbuilder_lisp::host::run(BufReader::new(answers), output));
    let mut session = Session::new(
        Surface::CommandLine,
        [
            Permission::Read,
            Permission::FileRead,
            Permission::FileWrite,
        ],
    );
    session.roots = Roots::new([&env.dir], [&env.dir]).unwrap();
    let mut printed = String::new();
    let report = routine::serve(
        &env.document,
        &env.commands,
        &mut session,
        ("test", &text),
        7,
        &mut BufReader::new(&mut requests),
        &mut input,
        &mut |text| printed.push_str(text),
    );
    drop(input);
    process.join().unwrap();
    match report.failure {
        None => Ok(printed),
        Some(failure) => Err(format!("{:?}", failure.error.arguments())),
    }
}

#[test]
fn a_file_is_written_when_it_is_closed_and_when_the_routine_ends() {
    let env = Env::new();
    let printed = run(
        &env,
        "(setq f (open \"@a.txt\" \"w\"))
         (write-line \"çizgi\" f)
         (prin1 (findfile \"@a.txt\"))
         (close f)
         (setq f (open \"@a.txt\" \"a\")) (princ 2 f) (close f)
         (setq f (open \"@a.txt\" \"r\"))
         (prin1 (list (read-line f) (read-line f) (read-line f) (null (findfile \"@a.txt\"))))
         (setq g (open \"@b.csv\" \"w\" \"utf8-bom\")) (write-line \"x\" g)
         (prin1 (list (open \"@none.txt\" \"r\") (open \"@none/a.txt\" \"w\")))
         (princ)",
    );
    assert_eq!(printed.unwrap(), "nil(\"çizgi\" \"2\" nil nil)(nil nil)");
    let read = |name: &str| std::fs::read_to_string(env.dir.join(name)).unwrap();
    assert_eq!(read("a.txt"), "çizgi\n2");
    assert_eq!(read("b.csv"), "\u{feff}x\n");
}

#[test]
fn an_older_text_keeps_its_code_page() {
    let env = Env::new();
    let path = env.dir.join("old.txt");
    // `ğ` in the Turkish code page.
    std::fs::write(&path, b"a\xf0\r\n").unwrap();
    let printed = run(
        &env,
        "(setq f (open \"@old.txt\" \"r\")) (princ (read-line f))
         (setq f (open \"@old.txt\" \"a\")) (write-line \"ş\" f) (princ)",
    );
    assert_eq!(printed.unwrap(), "ağ");
    assert_eq!(std::fs::read(&path).unwrap(), b"a\xf0\r\n\xfe\n");
}

#[test]
fn files_out_of_reach_and_routine_files_are_refused() {
    let env = Env::new();
    let outside = std::env::temp_dir().join("draftbuilder-outside.txt");
    let outside = outside.to_string_lossy().replace('\\', "/");
    for (text, code) in [
        (
            format!("(open \"{outside}\" \"w\")"),
            "cmd.path.outside_roots",
        ),
        ("(open \"@a.LSP\" \"w\")".to_owned(), "db.cmd.routine_file"),
        (
            "(open \"@a.lsp. \" \"a\")".to_owned(),
            "db.cmd.routine_file",
        ),
        (
            "(setq f (open \"@a.txt\" \"w\")) (close f) (write-line \"a\" f)".to_owned(),
            "WRITE-LINE: the file is closed",
        ),
    ] {
        let error = run(&env, &text).unwrap_err();
        assert!(error.contains(code), "{text}: {error}");
    }
    assert!(!env.dir.join("a.lsp").exists());
}
