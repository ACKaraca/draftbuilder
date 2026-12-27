//! The language: what a routine's text evaluates to, its errors and its limits.

#![allow(clippy::unwrap_used, reason = "test code")]

use std::sync::Arc;

use draftbuilder_lisp::error::{Error, Kind, LIMIT, Result, STOPPED};
use draftbuilder_lisp::eval::{Interpreter, STACK_BYTES, Signal};
use draftbuilder_lisp::host::Host;
use draftbuilder_lisp::value::live_bytes;
use serde_json::{Value as Json, json};

/// An application that notes what it is asked.
#[derive(Default)]
struct Notes {
    printed: String,
    typed: Vec<String>,
    set: Vec<(String, String)>,
    asked: Vec<Json>,
    /// What the user answers, the first one first.
    answers: std::collections::VecDeque<Json>,
}

impl Host for Notes {
    fn print(&mut self, text: &str) -> Result<()> {
        self.printed.push_str(text);
        Ok(())
    }

    fn source(&mut self, path: &str) -> Result<String> {
        match path {
            "tools.lsp" => Ok("(defun twice (x) (* 2 x))".to_owned()),
            _ => Err(Error::new("lisp.drawing", "no such file")),
        }
    }

    fn command(&mut self, text: &str) -> Result<()> {
        if text == "REFUSED" {
            return Err(Error::new("lisp.drawing", "no such command"));
        }
        self.typed.push(text.to_owned());
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        self.typed.push("(pause)".to_owned());
        Ok(())
    }

    fn input(&mut self, request: &Json) -> Result<Json> {
        self.asked.push(request.clone());
        self.answers
            .pop_front()
            .ok_or_else(|| Error::new("lisp.drawing", "no user"))
    }

    fn cancel(&mut self) -> Result<()> {
        self.typed.push("(cancel)".to_owned());
        Ok(())
    }

    fn setting(&mut self, name: &str) -> Result<Option<Json>> {
        Ok(match name.to_uppercase().as_str() {
            "LUNITS" => Some(json!(2)),
            "LUPREC" => Some(json!(4)),
            "AUNITS" | "AUPREC" => Some(json!(0)),
            "CMDECHO" => Some(json!(true)),
            "LASTPOINT" => Some(json!([1.5, 2.0])),
            _ => None,
        })
    }

    fn set_setting(&mut self, name: &str, text: &str) -> Result<bool> {
        self.set.push((name.to_owned(), text.to_owned()));
        Ok(name.eq_ignore_ascii_case("CMDECHO"))
    }

    fn request(&mut self, method: &str, params: &Json) -> Result<Json> {
        self.asked.push(json!([method, params]));
        self.answers
            .pop_front()
            .ok_or_else(|| Error::new("lisp.drawing", "no drawing"))
    }
}

/// Runs `text` on a thread with the stack a routine gets, and returns the printed last value or the
/// error, with the notes of the application.
fn run(text: &str) -> (std::result::Result<String, Error>, Notes) {
    run_with(Notes::default(), text)
}

fn run_with(mut notes: Notes, text: &str) -> (std::result::Result<String, Error>, Notes) {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, move || {
                let result = {
                    let stop = Arc::new(Signal::default());
                    let mut interpreter = Interpreter::new(&mut notes, stop).unwrap();
                    let value = interpreter.load("test.lsp", text);
                    value.map(|value| interpreter.print(&value, true))
                };
                assert_eq!(live_bytes(), 0, "{text}: values are left over");
                (result, notes)
            })
            .unwrap()
            .join()
            .unwrap()
    })
}

fn value(text: &str) -> String {
    run(text).0.unwrap()
}

fn error(text: &str) -> Error {
    run(text).0.unwrap_err()
}

fn check(rows: &[(&str, &str)]) {
    for (text, wanted) in rows {
        let (result, _) = run(text);
        assert_eq!(result.as_deref(), Ok(*wanted), "{text}");
    }
}

#[test]
fn the_reader_reads_every_kind_of_value() {
    check(&[
        ("'(1 -2 3.5 .5 1e3)", "(1 -2 3.5 0.5 1000.0)"),
        (
            "2147483648",
            "2147480000.0".replace("2147480000.0", "2.14748e+09").leak(),
        ),
        ("'(a . b)", "(A . B)"),
        ("'(0 . \"LINE\")", "(0 . \"LINE\")"),
        ("'(1 2 . 3)", "(1 2 . 3)"),
        ("'(1 . (2 3))", "(1 2 3)"),
        (r#""a\"b\\c\n\101\U+00B0""#, "\"a\\\"b\\\\c\\nA°\""),
        ("; note\n;| a\nblock |; 'x ; end", "X"),
        ("'1+", "1+"),
        ("()", "nil"),
    ]);
}

#[test]
fn a_text_that_cannot_be_read_names_its_line() {
    for (text, wanted) in [
        ("(princ 1)\n(+ 1 2", "a list is not closed (line 2)"),
        ("\n\"open", "a string is not closed (line 2)"),
        ("1)", "a closing parenthesis too many (line 1)"),
        (
            "(1 . 2 3)",
            "a pair needs one value on each side of its dot (line 1)",
        ),
        (";| open", "a comment is not closed (line 1)"),
    ] {
        assert_eq!(error(text).text, wanted, "{text}");
    }
    assert_eq!(error(&"(".repeat(5000)).code, LIMIT);
}

#[test]
fn numbers_stay_whole_until_a_real_joins() {
    check(&[
        ("(+ 1 2 3)", "6"),
        ("(/ 7 2)", "3"),
        ("(/ 7 2.0)", "3.5"),
        ("(- 5)", "-5"),
        ("(* 2 1.5)", "3.0"),
        ("(+ 2147483647 1)", "2.14748e+09"),
        ("(rem 7 -3)", "1"),
        ("(max 1 2.5)", "2.5"),
        ("(fix -2.9)", "-2"),
        ("(expt 2 10)", "1024"),
        ("(expt 2.0 0.5)", "1.41421"),
        ("(logand 7 12)", "4"),
        ("(logior 1 4)", "5"),
        ("(lsh 1 4)", "16"),
        ("(1+ 4)", "5"),
        ("(sqrt 16)", "4.0"),
        ("(= 1 1.0)", "T"),
        ("(= \"a\" \"a\" \"b\")", "nil"),
        ("(< 1 2 3)", "T"),
        ("(< 1 3 2)", "nil"),
        ("(< \"a\" \"b\")", "T"),
        ("(<= 0 -0.0)", "T"),
        ("(>= -0.0 0)", "T"),
        ("(/= 1 2)", "T"),
        ("(angle '(0 0) '(0 -1))", "4.71239"),
        ("(polar '(1 1) 0 2)", "(3.0 1.0)"),
        ("(distance '(0 0) '(3 4))", "5.0"),
        ("(inters '(0 0) '(2 2) '(0 2) '(2 0))", "(1.0 1.0)"),
        ("(inters '(0 0) '(1 0) '(5 1) '(5 2))", "nil"),
        ("(inters '(0 0) '(1 0) '(5 1) '(5 2) nil)", "(5.0 0.0)"),
        ("(inters '(0 0) '(1 0) '(0 1) '(1 1) nil)", "nil"),
    ]);
    assert_eq!(error("(/ 1 0)").code, "lisp.value");
    assert_eq!(error("(sqrt -1)").code, "lisp.value");
    assert_eq!(error("(+ 1 \"2\")").code, "lisp.type");
}

#[test]
fn lists_are_taken_apart_and_put_together() {
    check(&[
        ("(cadr '(1 2 3))", "2"),
        ("(caddr '(1 2 3))", "3"),
        ("(cdar '((1 . 2)))", "2"),
        ("(car nil)", "nil"),
        ("(cons 1 '(2))", "(1 2)"),
        ("(cons 1 2)", "(1 . 2)"),
        ("(append '(1) '(2 3) nil '(4))", "(1 2 3 4)"),
        ("(reverse '(1 2 3))", "(3 2 1)"),
        ("(nth 1 '(a b c))", "B"),
        ("(nth 9 '(a b c))", "nil"),
        (
            "(cdr (assoc 8 '((0 . \"LINE\") (8 . \"WALL\"))))",
            "\"WALL\"",
        ),
        (
            "(subst '(8 . \"B\") '(8 . \"A\") '((0 . \"X\") (8 . \"A\")))",
            "((0 . \"X\") (8 . \"B\"))",
        ),
        ("(member 2 '(1 2 3))", "(2 3)"),
        ("(length '(1 2))", "2"),
        ("(mapcar '+ '(1 2 3) '(10 20))", "(11 22)"),
        ("(mapcar '(lambda (x) (* x x)) '(1 2 3))", "(1 4 9)"),
        ("(apply '+ '(1 2 3))", "6"),
        ("(vl-sort '(3 1 2 1) '<)", "(1 1 2 3)"),
        ("(vl-sort '(3 1 2) '(lambda (a b) t))", "(2 1 3)"),
        ("(vl-remove-if 'zerop '(0 1 0 2))", "(1 2)"),
        ("(vl-remove-if-not 'zerop '(0 1 0))", "(0 0)"),
        ("(vl-position 'c '(a b c))", "2"),
        ("(vl-some 'zerop '(1 0))", "T"),
        ("(vl-every 'zerop '(0 1))", "nil"),
        ("(equal '(1 (2.0 3)) '(1 (2 3)))", "T"),
        ("(equal 1.0 1.0001 0.001)", "T"),
        ("(eq '(1) '(1))", "nil"),
        (
            "(list (atom 1) (atom '(1)) (listp nil) (null nil))",
            "(T nil T T)",
        ),
    ]);
}

#[test]
fn strings_and_numbers_change_into_each_other() {
    check(&[
        ("(strcat \"a\" \"b\" \"\")", "\"ab\""),
        ("(strlen \"çizgi\")", "5"),
        ("(substr \"abcdef\" 2 3)", "\"bcd\""),
        ("(substr \"abc\" 9)", "\"\""),
        ("(strcase \"abc\")", "\"ABC\""),
        ("(strcase \"ABC\" t)", "\"abc\""),
        ("(atoi \"12abc\")", "12"),
        ("(atof \" 2.5e\")", "2.5"),
        ("(atof \"x\")", "0.0"),
        ("(itoa -5)", "\"-5\""),
        ("(rtos 2.5)", "\"2.5000\""),
        ("(rtos 2.5 2 0)", "\"2\""),
        ("(rtos -0.001 2 1)", "\"0.0\""),
        ("(rtos 1250.0 1 2)", "\"1.25E+03\""),
        ("(angtos (/ pi 2))", "\"90\""),
        ("(angtos (* pi 1.99999) 0 0)", "\"0\""),
        ("(chr 65)", "\"A\""),
        ("(ascii \"A\")", "65"),
        ("(read \"(a 1)\")", "(A 1)"),
        ("(wcmatch \"WALL-01\" \"DOOR*,WALL-##\")", "T"),
        ("(wcmatch \"WALL\" \"~W*\")", "nil"),
        ("(wcmatch \"b2\" \"[a-c]#\")", "T"),
        ("(wcmatch \"b2\" \"[~a-c]*\")", "nil"),
        ("(wcmatch \"a*\" \"a`*\")", "T"),
        ("(vl-string-search \"b\" \"abab\" 2)", "3"),
        ("(vl-string-subst \"X\" \"a\" \"aa\")", "\"Xa\""),
        ("(vl-string-trim \" -\" \"- a -\")", "\"a\""),
        ("(vl-prin1-to-string '(1 \"a\"))", "\"(1 \\\"a\\\")\""),
    ]);
}

#[test]
fn control_forms_and_dynamic_scope() {
    check(&[
        ("(if nil 1 2)", "2"),
        ("(cond ((= 1 2) 'a) (7) (t 'c))", "7"),
        ("(setq n 0) (while (< n 5) (setq n (1+ n)))", "5"),
        ("(setq n 0) (repeat 3 (setq n (+ n 2)))", "6"),
        (
            "(setq x 9 s 0) (foreach x '(1 2 3) (setq s (+ s x))) (list x s)",
            "(9 6)",
        ),
        (
            "(defun f (a / b) (setq b (* a 2)) (+ a b)) (setq b 7) (list (f 1) b)",
            "(3 7)",
        ),
        (
            "(defun inner () v) (defun outer (/ v) (setq v 5) (inner)) (outer)",
            "5",
        ),
        (
            "(defun fact (n) (if (< n 2) 1 (* n (fact (1- n))))) (fact 10)",
            "3628800",
        ),
        ("(and 1 nil 2)", "nil"),
        ("(or nil 3)", "T"),
        ("((lambda (x) (1+ x)) 4)", "5"),
        ("(set 'q 3) q", "3"),
        ("(type 1.5)", "REAL"),
        ("(load \"tools.lsp\") (twice 4)", "8"),
        ("(load \"none.lsp\" 'missing)", "MISSING"),
    ]);
}

#[test]
fn an_error_is_told_while_the_local_variables_still_have_their_values() {
    let (result, notes) = run("(defun c:job (/ *error* old)
           (defun *error* (msg) (princ (strcat msg \" / \" old)))
           (setq old \"saved\")
           (vl-catch-all-apply '(lambda () (/ 1 0)))
           (nofunction 1))
         (princ \"start \")
         (c:job)");
    let error = result.unwrap_err();
    assert_eq!(
        error.text,
        "no function named NOFUNCTION (test.lsp, line 7)"
    );
    assert_eq!(notes.printed, "start no function named NOFUNCTION / saved");
    check(&[
        ("(vl-catch-all-error-p (vl-catch-all-apply '/ '(1 0)))", "T"),
        (
            "(vl-catch-all-error-message (vl-catch-all-apply '/ '(1 0)))",
            "\"/: division by zero\"",
        ),
    ]);
}

#[test]
fn a_routine_cannot_take_more_than_its_limits() {
    assert_eq!(error("(defun f (n) (1+ (f n))) (f 1)").code, LIMIT);
    let nested = "(setq a (list '+ nil)) (repeat 50000 (setq a (list 'apply a))) (apply 'apply a)";
    assert_eq!(error(nested).code, LIMIT);
    // Out of memory cannot be caught, or the routine could go on for ever.
    let grown = error("(vl-catch-all-apply '(lambda () (while t (setq l (cons 1 l)))))");
    assert_eq!(
        (grown.code, &*grown.text),
        (LIMIT, "out of memory (test.lsp, line 1)")
    );
    assert_eq!(
        error("(setq s \"ab\") (while t (setq s (strcat s s)))").code,
        LIMIT
    );
    // Values nested deeper than any stack are printed, compared and released.
    check(&[(
        "(repeat 300000 (setq a (list a) b (list b))) (list (equal a b) (strlen (vl-princ-to-string a)))",
        "(T 403)",
    )]);
}

#[test]
fn a_routine_that_never_ends_is_stopped() {
    let mut notes = Notes::default();
    let stop = Arc::new(Signal::default());
    let flag = Arc::clone(&stop);
    let waiting = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        flag.stop();
    });
    let mut interpreter = Interpreter::new(&mut notes, stop).unwrap();
    let error = interpreter.load("loop.lsp", "(while t)").unwrap_err();
    waiting.join().unwrap();
    assert_eq!(error.code, STOPPED);
    assert_eq!(error.kind, Kind::Fatal);
}

#[test]
fn an_interrupted_routine_keeps_what_was_defined() {
    let mut notes = Notes::default();
    let signal = Arc::new(Signal::default());
    let mut interpreter = Interpreter::new(&mut notes, Arc::clone(&signal)).unwrap();
    interpreter
        .load(
            "a.lsp",
            "(defun c:bolt () 7) (defun helper () 1) (setq c:no 1)",
        )
        .unwrap();
    assert_eq!(interpreter.commands(), ["BOLT"]);
    signal.interrupt();
    let error = interpreter.load("loop.lsp", "(while t)").unwrap_err();
    assert_eq!((error.code, error.kind), (STOPPED, Kind::Plain));
    let value = interpreter.load("b.lsp", "(c:bolt)").unwrap();
    assert_eq!(interpreter.print(&value, true), "7");
}

#[test]
fn the_user_is_asked_with_the_limits_of_the_next_question_only() {
    let mut notes = Notes::default();
    notes.answers.extend([
        json!({"point": [1.0, 2.5]}),
        json!({"text": "Yes"}),
        json!(null),
        json!({"number": 4.0}),
        json!({"number": 4}),
        json!({"text": "two words"}),
        json!(null),
        json!({"object": "abc", "point": [3.0, 4.0]}),
        json!(null),
    ]);
    let (result, notes) = run_with(
        notes,
        "(initget 1 \"Yes No\")
         (setq all (list (getpoint '(5 6 0) \"First: \") (progn (initget \"Yes No\") (getkword \"Sure? \"))
           (getdist) (getreal) (getint \"Count: \") (getstring t \"Name: \") (getstring)
           (cadr (entsel)) (getcorner '(1 1))))",
    );
    assert_eq!(
        result.unwrap(),
        "((1.0 2.5 0.0) \"Yes\" nil 4.0 4 \"two words\" \"\" (3.0 4.0 0.0) nil)"
    );
    assert_eq!(
        notes.asked[0],
        json!({"kind": "point", "prompt": "First: ", "base": [5.0, 6.0], "bits": 1, "keywords": "Yes No"})
    );
    assert_eq!(notes.asked[2]["bits"], 0);
    assert_eq!(notes.asked[5]["spaces"], true);
    assert_eq!(error("(getkword)").code, "lisp.value");
}

#[test]
fn command_types_its_arguments() {
    let (result, notes) = run(
        "(command \"_.LINE\" '(0 0) (list 10.5 0.0 0.0) '(1 2 3) \"\")
         (command) (command \"CIRCLE\" pause nil) (vl-cmdf \"TEXT\" 2.5 \"two words\")",
    );
    assert_eq!(result.unwrap(), "T");
    assert_eq!(
        notes.typed,
        [
            "_.LINE",
            "0,0",
            "10.5,0",
            "1,2,3",
            "",
            "(cancel)",
            "CIRCLE",
            "(pause)",
            "(cancel)",
            "TEXT",
            "2.5",
            "two words"
        ]
    );
    assert_eq!(
        error("(command \"REFUSED\")").text,
        "no such command (test.lsp, line 1)"
    );
}

#[test]
fn settings_are_read_and_set_and_a_missing_one_is_told_once() {
    let (result, notes) = run("(setq old (getvar \"CMDECHO\") blip (getvar \"BLIPMODE\"))
         (setvar \"CMDECHO\" 0) (setvar \"BLIPMODE\" 1)
         (setq now (getvar \"blipmode\"))
         (setvar \"BLIPMODE\" blip) (setvar \"CMDECHO\" old)
         (list old blip now (getvar \"LASTPOINT\"))");
    assert_eq!(result.unwrap(), "(1 nil 1 (1.5 2.0))");
    assert_eq!(notes.printed, "\nDraftBuilder has no setting BLIPMODE.\n");
    assert_eq!(notes.set[0], ("CMDECHO".to_owned(), "0".to_owned()));
}

#[test]
fn values_print_as_they_are_read() {
    assert_eq!(
        value("'(\"a\" b 0.1 100000.0 1234567.0 0.00001)"),
        "(\"a\" B 0.1 100000.0 1.23457e+06 1e-05)"
    );
    assert_eq!(
        run("(princ \"a\") (prin1 \"a\") (print 1) (terpri) (prompt \"p\") (princ)")
            .1
            .printed,
        "a\"a\"\n1 \np"
    );
}

#[test]
fn a_record_is_a_list_of_groups_and_goes_back_as_one() {
    let record = json!([
        "LINE",
        [
            [8, "0"],
            [10, [1.0, 2.0, 0.0]],
            [62, 3],
            [1001, "ACME"],
            [1000, "x"],
            [1001, "OTHER"]
        ]
    ]);
    let notes = Notes {
        answers: [json!("id"), record, json!(true)].into(),
        ..Notes::default()
    };
    let (value, notes) = run_with(
        notes,
        "(setq l (entget (entlast) '(\"ac*\")))
         (entmod (subst '(62 . 1) (assoc 62 l) l))
         (cdr l)",
    );
    assert_eq!(
        value.unwrap(),
        "((0 . \"LINE\") (8 . \"0\") (10 1.0 2.0 0.0) (62 . 3) (-3 (\"ACME\" (1000 . \"x\"))))"
    );
    let sent = json!([
        "LINE",
        [
            [8, "0"],
            [10, [1.0, 2.0, 0.0]],
            [62, 1],
            [1001, "ACME"],
            [1000, "x"]
        ]
    ]);
    assert_eq!(
        notes.asked[2],
        json!(["object.write", {"object": "id", "record": sent}])
    );
}

#[test]
fn a_selection_set_keeps_its_objects_once_and_in_order() {
    let notes = Notes {
        answers: [json!(["a", "b", "c"]), json!("d")].into(),
        ..Notes::default()
    };
    let (value, notes) = run_with(
        notes,
        "(setq s (ssget \"_X\" '((0 . \"LINE\") (-4 . \"<NOT\") (62 . 1) (-4 . \"NOT>\"))) d (entlast))
         (ssadd d s) (ssadd (ssname s 0) s) (ssdel (ssname s 1) s)
         (command s)
         (list (sslength s) (type s) (ssmemb d s) (ssname s 3) (eq (ssadd) (ssadd)))",
    );
    assert_eq!(value.unwrap(), "(3 PICKSET <object d> nil nil)");
    assert_eq!(notes.typed, ["a c d"]);
    assert_eq!(
        notes.asked[0],
        json!(["object.select", {"method": "everything",
            "filter": [[0, "LINE"], [-4, "<NOT"], [62, 1], [-4, "NOT>"]]}])
    );
}

#[test]
fn files_are_read_and_written_by_lines_and_characters() {
    let notes = Notes {
        answers: [
            json!("one\r\ntwo\n\nx"),
            json!(4),
            json!(null),
            json!(null),
            json!(null),
            json!(null),
            json!(null),
        ]
        .into(),
        ..Notes::default()
    };
    let (result, notes) = run_with(
        notes,
        "(setq f (open \"in.txt\" \"r\") l nil)
         (setq l (list (type f) (read-char f) (read-line f) (read-line f) (read-line f) (read-char f)
                       (read-line f) (read-char f)))
         (close f)
         (setq f (open \"out.csv\" \"W\" \"utf8-BOM\"))
         (write-line \"a;b\" f) (princ 1.5 f) (write-char 10 f)
         (close f)
         (list l (open \"none.txt\" \"r\"))",
    );
    assert_eq!(
        result.unwrap(),
        "((FILE 111 \"ne\" \"two\" \"\" 120 nil nil) nil)"
    );
    assert_eq!(
        notes.asked,
        [
            json!(["file.read", {"path": "in.txt"}]),
            json!(["file.open", {"path": "out.csv", "append": false, "mark": true}]),
            json!(["file.write", {"file": 4, "text": "a;b\n"}]),
            json!(["file.write", {"file": 4, "text": "1.5"}]),
            json!(["file.write", {"file": 4, "text": "\n"}]),
            json!(["file.close", {"file": 4}]),
            json!(["file.read", {"path": "none.txt"}]),
        ]
    );
}

#[test]
fn the_parts_of_a_file_name() {
    check(&[
        (r#"(vl-filename-directory "C:\\a\\b.c.dwg")"#, r#""C:\\a""#),
        (r#"(vl-filename-base "C:\\a\\b.c.dwg")"#, r#""b.c""#),
        (r#"(vl-filename-extension "/x.y/b.dwg")"#, r#"".dwg""#),
        (r#"(vl-filename-extension "/x.y/b")"#, "nil"),
        (r#"(vl-filename-directory "b.dwg")"#, r#""""#),
    ]);
    assert_eq!(error("(close 1)").code, "lisp.type");
}
