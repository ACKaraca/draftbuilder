//! The objects of the drawing in a Lisp routine: groups, changes, new objects, selection sets with
//! filters and tables.

#![allow(clippy::unwrap_used, reason = "test code")]

mod common;

use std::io::BufReader;

use arc_command::{Permission, Session, Surface};
use common::Env;
use draftbuilder_commands::routine;
use serde_json::json;

/// A drawing in millimeters.
fn drawing() -> Env {
    let mut env = Env::new();
    env.run("draftbuilder.drawing.new", json!({"unit": "millimeter"}));
    env
}

/// Runs `text`, whose last form prints, and returns what it printed or the error of the routine.
fn run(env: &Env, text: &str) -> Result<String, String> {
    let (mut requests, output) = std::io::pipe().unwrap();
    let (answers, mut input) = std::io::pipe().unwrap();
    let process =
        std::thread::spawn(move || draftbuilder_lisp::host::run(BufReader::new(answers), output));
    let mut session = Session::new(Surface::CommandLine, [Permission::Read, Permission::Edit]);
    let mut printed = String::new();
    let report = routine::serve(
        &env.document,
        &env.commands,
        &mut session,
        ("test", text),
        7,
        &mut BufReader::new(&mut requests),
        &mut input,
        &mut |text| printed.push_str(text),
    );
    drop(input);
    process.join().unwrap();
    match report.failure {
        None => Ok(printed),
        Some(failure) => Err(failure
            .error
            .arguments()
            .iter()
            .fold(failure.error.code().to_owned(), |all, (_, value)| {
                format!("{all} {value:?}")
            })),
    }
}

fn shown(env: &Env, text: &str) -> String {
    run(env, text).unwrap()
}

#[test]
fn groups_are_read_and_changed() {
    let env = drawing();
    let printed = shown(
        &env,
        "(command \"LINE\" '(1 2) '(4 6) \"\")
         (setq e (entlast) l (entget e))
         (defun g (c) (cdr (assoc c l)))
         (prin1 (list (g 0) (g 8) (g 10) (g 11) (g 410) (g 62) (eq (g -1) e)))
         (entmod (subst '(11 9.0 9.0 0.0) (assoc 11 l) (append l '((62 . 1)))))
         ; Only the layer, which is new.
         (entmod (list (cons -1 e) '(8 . \"Walls\")))
         (setq l (entget e))
         (prin1 (list (g 8) (g 10) (g 11) (g 62)))
         (setq new '((0 . \"LAYER\") (100 . \"AcDbLayerTableRecord\") (2 . \"Pipes\") (70 . 0) (62 . 5)))
         (prin1 (list (null (entmakex new)) (entmakex new) (assoc 62 (tblsearch \"LAYER\" \"Pipes\"))))
         (prin1 (cdr (assoc 62 (tblsearch \"layer\" \"WALLS\"))))",
    );
    assert_eq!(
        printed,
        "(\"LINE\" \"0\" (1.0 2.0 0.0) (4.0 6.0 0.0) \"Model\" nil T)\
         (\"Walls\" (1.0 2.0 0.0) (9.0 9.0 0.0) 1)(nil nil (62 . 5))7"
    );
    // The whole routine is one step.
    env.document.undo().wait().unwrap();
    assert_eq!(shown(&env, "(prin1 (entlast))"), "nil");
}

#[test]
fn objects_are_made_and_walked_through() {
    let env = drawing();
    let printed = shown(
        &env,
        "(entmake '((0 . \"CIRCLE\") (10 5.0 5.0 0.0) (40 . 2.5)))
         (setq a (entmakex (list '(0 . \"ARC\") '(10 0 0) '(40 . 1) '(50 . 0.0) (cons 51 (/ pi 2)))))
         (entmake '((0 . \"LWPOLYLINE\") (100 . \"AcDbEntity\") (100 . \"AcDbPolyline\") (90 . 3) (70 . 1)
           (10 0.0 0.0) (10 4.0 0.0) (42 . 1.0) (10 4.0 3.0)))
         (entmake '((0 . \"POLYLINE\") (66 . 1) (70 . 0)))
         (entmake '((0 . \"VERTEX\") (10 0.0 0.0 0.0)))
         (entmake '((0 . \"VERTEX\") (10 7.0 7.0 0.0)))
         (entmake '((0 . \"SEQEND\")))
         (entmake '((0 . \"TEXT\") (1 . \"Hi\") (10 1.0 1.0 0.0) (40 . 2.0) (50 . 0.5)))
         (prin1 (cdr (assoc 51 (entget a))))
         (setq e (entnext))
         (while e (princ (cdr (assoc 0 (entget e)))) (princ \" \") (setq e (entnext e)))
         (princ (rtos (cdr (assoc 50 (entget (entlast)))) 2 3))
         (entdel a) (prin1 (entget a)) (prin1 (cdr (assoc 0 (entget (entnext a)))))",
    );
    assert_eq!(
        printed,
        "1.5708CIRCLE ARC LWPOLYLINE LWPOLYLINE TEXT 0.500nil\"LWPOLYLINE\""
    );
}

#[test]
fn an_attribute_is_reached_and_changed_from_its_reference() {
    let mut env = drawing();
    env.run(
        "draftbuilder.draw.circle",
        json!({"shape": {"mode": "center", "center": [0.0, 0.0], "radius": 5.0}}),
    );
    env.run(
        "draftbuilder.block.define",
        json!({"name": "Post", "objects": ["last"], "base": [0.0, 0.0], "sources": "delete"}),
    );
    let shown_at = json!({"name": "Post", "points": [[90.0, 0.0]]});
    let reference = env.run("draftbuilder.block.insert", shown_at)["ids"][0].clone();
    env.run(
        "draftbuilder.block.attribute_define",
        json!({"object": reference, "tag": "NUMBER", "position": [91.0, 2.0], "height": 2.5}),
    );
    let printed = shown(
        &env,
        "(entmake '((0 . \"INSERT\") (66 . 1) (2 . \"Post\") (10 10.0 0.0 0.0)))
         (entmake '((0 . \"ATTRIB\") (10 11.0 2.0 0.0) (40 . 2.5) (1 . \"7\") (2 . \"NUMBER\") (70 . 0)))
         (entmake '((0 . \"SEQEND\")))
         (setq e (entlast) a (entnext e) l (entget a))
         (prin1 (list (cdr (assoc 0 l)) (cdr (assoc 1 l))))
         (entmod (subst '(1 . \"8\") (assoc 1 l) l))
         (prin1 (cdr (assoc 1 (entget a))))
         (prin1 (cdr (assoc 0 (entget (entnext a)))))
         (prin1 (entnext (entnext a)))
         (setq b (tblsearch \"BLOCK\" \"post\"))
         (prin1 (cdr (assoc 0 (entget (cdr (assoc -2 b))))))
         (prin1 (cdr (assoc 2 (tblnext \"BLOCK\" T))))
         (prin1 (tblnext \"BLOCK\"))",
    );
    assert_eq!(
        printed,
        "(\"ATTRIB\" \"7\")\"8\"\"SEQEND\"nil\"CIRCLE\"\"Post\"nil"
    );
}

#[test]
fn a_selection_takes_what_the_method_and_the_filter_say() {
    let env = drawing();
    let printed = shown(
        &env,
        "(defun n (s) (if s (sslength s) 0))
         (command \"LINE\" '(0 0) '(10 0) \"\")
         (command \"CIRCLE\" '(5 5) 1)
         (command \"CIRCLE\" '(25 5) 3)
         (entmod (append (entget (entlast)) '((8 . \"Pipes\") (62 . 1))))
         (prin1 (list
           (n (ssget \"X\"))
           (n (ssget \"_X\" '((0 . \"CIRCLE,ARC\"))))
           (n (ssget \"X\" '((8 . \"pip*\") (410 . \"Model\"))))
           (n (ssget \"X\" '((62 . 256))))
           (n (ssget \"X\" '((-4 . \">\") (40 . 2.0))))
           (n (ssget \"W\" '(-1 -1) '(11 11)))
           (n (ssget \"C\" '(9 -1) '(24 11) '((0 . \"CIRCLE\"))))
           (n (ssget \"P\"))
           (n (ssget \"CP\" '((-1 -1) (30 -1) (30 3))))
           (n (ssget \"F\" '((5 -1) (5 20))))
           (n (ssget '(5 0)))
           (n (ssget \"X\" '((0 . \"TEXT\"))))
           (cdr (assoc 40 (entget (ssname (ssget \"L\") 0))))))
         (command \"MOVE\" (ssget \"X\" '((0 . \"CIRCLE\"))) \"\" '(0 0) '(100 0))
         (prin1 (cdr (assoc 10 (entget (entlast)))))
         (command \"COPY\" (entlast) \"_W\" '(-1 -1) '(11 1) \"\" '(0 0) '(0 50) \"\")
         (prin1 (n (ssget \"X\")))
         (command \"ERASE\" (ssget \"X\") \"\")
         (prin1 (ssget \"X\"))",
    );
    assert_eq!(printed, "(3 2 1 2 1 2 1 1 2 2 1 0 3.0)(125.0 5.0 0.0)5nil");
}

#[test]
fn extended_data_is_kept_by_application() {
    let env = drawing();
    let printed = shown(
        &env,
        "(regapp \"ACME\")
         (entmake '((0 . \"POINT\") (10 1 1) (-3 (\"ACME\" (1000 . \"pump\") (1070 . 4)))))
         (setq e (entlast))
         (entmod (list (cons -1 e) '(-3 (\"OTHER\" (1040 . 2.5)))))
         (entmod (list (cons -1 e) '(62 . 2)))
         (prin1 (assoc -3 (entget e '(\"*\"))))
         (prin1 (assoc -3 (entget e)))
         (prin1 (sslength (ssget \"X\" '((-3 (\"ACME\"))))))
         (prin1 (ssget \"X\" '((-3 (\"NONE\")))))",
    );
    assert_eq!(
        printed,
        "(-3 (\"ACME\" (1000 . \"pump\") (1070 . 4)) (\"OTHER\" (1040 . 2.5)))nil1nil"
    );
}

#[test]
fn what_the_drawing_cannot_hold_is_refused_and_nothing_stays() {
    let env = drawing();
    for (form, code) in [
        (
            "(entmake '((0 . \"3DSOLID\")))",
            "draft.dxf.object_unsupported",
        ),
        (
            "(entmake '((0 . \"INSERT\") (2 . \"NONE\") (10 0 0)))",
            "draft.dxf.object_block_unknown",
        ),
        (
            "(entmake '((0 . \"CIRCLE\") (10 0 0) (40 . \"wide\")))",
            "db.cmd.routine_group",
        ),
        (
            "(ssget \"X\" '((-4 . \"<OR\") (0 . \"LINE\")))",
            "db.cmd.selection_invalid",
        ),
    ] {
        let text = format!("(entmake '((0 . \"POINT\") (10 1 1))) {form}");
        let error = run(&env, &text).unwrap_err();
        assert!(error.contains(code), "{form}: {error}");
        assert_eq!(shown(&env, "(prin1 (entlast))"), "nil");
    }
}

#[test]
fn a_large_set_goes_to_one_command() {
    let env = drawing();
    let printed = shown(
        &env,
        "(setq i 0)
         (repeat 2000 (entmake (list '(0 . \"POINT\") (list 10 i 0))) (setq i (1+ i)))
         (setq e (entnext) n 0)
         (while e (setq n (1+ n) e (entnext e)))
         (command \"MOVE\" (ssget \"X\" '((0 . \"POINT\"))) \"\" '(0 0) '(0 9))
         (prin1 (list n (cdr (assoc 10 (entget (entlast))))))",
    );
    assert_eq!(printed, "(2000 (1999.0 9.0 0.0))");
}
