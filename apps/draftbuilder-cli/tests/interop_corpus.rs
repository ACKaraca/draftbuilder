//! The interoperability corpus: every version family of DXF is opened, saved and read back by a
//! reader written here from the group-code form alone, so the check shares no code with the mapping
//! it validates. The files and where they come from are in `data/interop/README.md`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "test code"
)]

mod common;

use common::{Harness, dxf_records, handle_of, quoted, value_of, values_of};

/// The corpus file of each DXF family, with whether the file declares handles of its own (R12 does
/// not).
const FAMILIES: [(&str, &[u8], bool); 7] = [
    ("r12", include_bytes!("data/interop/r12.dxf"), false),
    ("r2000", include_bytes!("data/interop/r2000.dxf"), true),
    ("r2004", include_bytes!("data/interop/r2004.dxf"), true),
    ("r2007", include_bytes!("data/interop/r2007.dxf"), true),
    ("r2010", include_bytes!("data/interop/r2010.dxf"), true),
    ("r2013", include_bytes!("data/interop/r2013.dxf"), true),
    ("r2018", include_bytes!("data/interop/r2018.dxf"), true),
];

/// The corpus file of the newest family, written with handles.
const R2018: &[u8] = include_bytes!("data/interop/r2018.dxf");

/// Asserts that the DXF text `saved` holds the corpus drawing: the layer `INTEROP`, the line from
/// `(0, 0)` to `(120.5, 40.25)`, the circle of radius `12.5` at `(60, 20)`, and the text `INTEROP`
/// 2.5 units high on the same layer — and nothing else.
fn assert_corpus_drawing(saved: &str) {
    let records = dxf_records(saved);
    assert!(
        records
            .iter()
            .any(|r| r[0].1 == "LAYER" && value_of(r, 2) == Some("INTEROP")),
        "the layer is written"
    );
    let line = records
        .iter()
        .find(|r| r[0].1 == "LINE")
        .expect("the line is written");
    assert_eq!(value_of(line, 8), Some("INTEROP"), "the line's layer");
    assert_eq!(values_of(line, 10), vec![0.0], "the line's start");
    assert_eq!(values_of(line, 20), vec![0.0]);
    assert_eq!(values_of(line, 30), vec![0.0]);
    assert_eq!(values_of(line, 11), vec![120.5], "the line's end");
    assert_eq!(values_of(line, 21), vec![40.25]);
    assert_eq!(values_of(line, 31), vec![0.0]);
    let circle = records
        .iter()
        .find(|r| r[0].1 == "CIRCLE")
        .expect("the circle is written");
    assert_eq!(value_of(circle, 8), Some("INTEROP"), "the circle's layer");
    assert_eq!(values_of(circle, 10), vec![60.0], "the circle's center");
    assert_eq!(values_of(circle, 20), vec![20.0]);
    assert_eq!(values_of(circle, 40), vec![12.5], "the circle's radius");
    let text = records
        .iter()
        .find(|r| r[0].1 == "TEXT")
        .expect("the text is written");
    assert_eq!(value_of(text, 8), Some("INTEROP"), "the text's layer");
    assert_eq!(value_of(text, 1), Some("INTEROP"), "the text's content");
    assert_eq!(values_of(text, 40), vec![2.5], "the text's height");
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r[0].1.as_str(), "LINE" | "CIRCLE" | "TEXT"))
            .count(),
        3,
        "the drawing holds three entities"
    );
}

/// The handle of each entity of a saved DXF text, in record order.
fn entity_handles(saved: &str) -> Vec<String> {
    dxf_records(&saved)
        .iter()
        .filter(|r| matches!(r[0].1.as_str(), "LINE" | "CIRCLE" | "TEXT"))
        .filter_map(|r| handle_of(r))
        .collect()
}

#[test]
fn every_dxf_family_in_the_corpus_opens_and_saves_with_the_same_drawing() {
    for (family, bytes, declares_handles) in FAMILIES {
        let mut h = Harness::new();
        let input = h.write(&format!("{family}.dxf"), bytes);
        let output = h.path(&format!("{family}.out.dxf"));
        let report = h.run(&format!(
            "OPEN path={}\nSAVE path={}\n",
            quoted(&input),
            quoted(&output)
        ));
        assert!(
            report.failure.is_none(),
            "the {family} family: {:?}",
            report.failure.as_ref().map(|f| f.error.code())
        );
        assert_corpus_drawing(&std::fs::read_to_string(&output).unwrap());

        // A file that declares handles keeps them; one that does not gets handles that differ.
        let handles = entity_handles(&std::fs::read_to_string(&output).unwrap());
        assert_eq!(handles.len(), 3, "the {family} family: three handles");
        if declares_handles {
            assert_eq!(handles, ["11", "12", "13"], "the {family} family");
        } else {
            let mut distinct = handles.clone();
            distinct.sort();
            distinct.dedup();
            assert_eq!(distinct.len(), 3, "the {family} family: distinct handles");
        }
    }
}

#[test]
fn a_saved_corpus_file_opens_again_with_the_same_drawing_and_fingerprint() {
    let mut first = Harness::new();
    let input = first.write("r2018.dxf", R2018);
    let once = first.path("once.dxf");
    let report = first.run(&format!(
        "OPEN path={}\nSAVE path={}\n",
        quoted(&input),
        quoted(&once)
    ));
    assert!(report.failure.is_none());
    assert_corpus_drawing(&std::fs::read_to_string(&once).unwrap());
    let fingerprint = draftbuilder_model::database::Database::of(&first.document.snapshot())
        .fingerprint()
        .expect("a saved drawing has a fingerprint");

    // The saved file is opened in a document of its own and saved again: the drawing, its handles
    // and its fingerprint are the ones the first save wrote.
    let mut second = Harness::new();
    let copy = second.path("once.dxf");
    std::fs::copy(&once, &copy).unwrap();
    let twice = second.path("twice.dxf");
    let report = second.run(&format!(
        "OPEN path={}\nSAVE path={}\n",
        quoted(&copy),
        quoted(&twice)
    ));
    assert!(report.failure.is_none());
    let saved = std::fs::read_to_string(&twice).unwrap();
    assert_corpus_drawing(&saved);
    assert_eq!(
        entity_handles(&saved),
        ["11", "12", "13"],
        "the handles of the first save are kept"
    );
    assert_eq!(
        draftbuilder_model::database::Database::of(&second.document.snapshot())
            .fingerprint()
            .expect("the second drawing has a fingerprint"),
        fingerprint,
        "the fingerprint is kept across the round trip"
    );
}

#[test]
fn hostile_dxf_input_is_a_typed_error_and_never_a_panic() {
    let bytes = FAMILIES[1].1;
    // A cut at a closed section boundary is read as far as it goes; any other cut is refused with a
    // code of the reader when it reaches the command. Both are typed, and a refusal leaves the
    // document empty. The list is short so the test stays a moment's work.
    let mut refusals = 0;
    for length in [2, 16, 40, 64, 128, 200, 341, 600] {
        let mut h = Harness::new();
        let path = h.write("cut.dxf", &bytes[..length]);
        let before = h.document.snapshot().revision();
        match h.run(&format!("OPEN path={}\n", quoted(&path))).failure {
            None => {}
            Some(failure) => {
                assert!(
                    failure.error.code().starts_with("io."),
                    "cut at {length}: {}",
                    failure.error.code()
                );
                assert_eq!(
                    h.document.snapshot().revision(),
                    before,
                    "a refusal leaves the document empty"
                );
                refusals += 1;
            }
        }
    }
    assert!(refusals > 0, "the corpus file has cuts that are refused");
}
