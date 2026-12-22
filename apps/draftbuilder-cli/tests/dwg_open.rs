//! The foundation's DWG fixture opened through the script's `OPEN` (`draftbuilder.drawing.open`): its
//! entities, its layer and its block come through, and the fingerprint and the handle seed of the file
//! are kept.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use arc_base::Limits;
use arc_io_dxf::{Group, ReadOptions};
use common::{Harness, dxf_records, value_of};
use draftbuilder_model::Handle;
use draftbuilder_model::database::Database;

#[test]
fn the_dwg_fixture_opens_with_its_entities_layer_and_block_and_keeps_its_identity() {
    let mut h = Harness::new();
    let bytes = arc_io_dwg::testing::sample_dwg_bytes().unwrap();
    let dwg = h.write("sample.dwg", &bytes);
    let output = h.path("sample.dxf");
    let report = h.run(&format!(
        "OPEN path={}\nSAVE path={}\n",
        common::quoted(&dwg),
        common::quoted(&output)
    ));
    assert!(
        report.failure.is_none(),
        "{:?}",
        report.failure.as_ref().map(|f| f.error.code())
    );

    // The entities, the layer and the block of the file, as the saved drawing holds them.
    let saved = std::fs::read_to_string(&output).unwrap();
    let records = dxf_records(&saved);
    assert!(
        records
            .iter()
            .any(|r| r[0].1 == "LAYER" && value_of(r, 2) == Some("WALLS"))
    );
    assert!(
        records
            .iter()
            .any(|r| r[0].1 == "LINE" && value_of(r, 8) == Some("WALLS"))
    );
    assert!(
        records
            .iter()
            .any(|r| r[0].1 == "INSERT" && value_of(r, 2) == Some("DOOR"))
    );
    assert!(
        records
            .iter()
            .any(|r| r[0].1 == "BLOCK" && value_of(r, 2) == Some("DOOR"))
    );
    assert_eq!(
        records.iter().filter(|r| r[0].1 == "CIRCLE").count(),
        1,
        "the circle of the block"
    );

    // The fingerprint of the file is the drawing's, and the handle high-water mark is at least the
    // handle seed the file declares (its next free handle, less one).
    let snapshot = h.document.snapshot();
    let database = Database::of(&snapshot);
    let fingerprint = database.fingerprint().unwrap();
    assert!(
        fingerprint
            .to_braced()
            .eq_ignore_ascii_case(arc_io_dwg::testing::FINGERPRINT_GUID),
        "{}",
        fingerprint.to_braced()
    );
    let read =
        arc_io_dwg::read(&bytes, &mut ReadOptions::with_limits(Limits::CONSTRAINED)).unwrap();
    let seed = read
        .drawing
        .header_variable("$HANDSEED")
        .and_then(|groups| groups.first())
        .and_then(Group::as_text)
        .and_then(|text| Handle::from_hex(text.trim()))
        .unwrap();
    assert!(
        database.top() >= seed.value() - 1,
        "{} is below the file's seed {}",
        database.top(),
        seed.value()
    );
}

/// The corpus file of each family the reader supports for writing, in family order.
const FAMILIES: [(&str, &[u8]); 3] = [
    ("2010", include_bytes!("data/interop/r2010.dwg")),
    ("2013", include_bytes!("data/interop/r2013.dwg")),
    ("2018", include_bytes!("data/interop/r2018.dwg")),
];

#[test]
fn every_dwg_family_in_the_corpus_opens_with_its_entities_layer_block_and_identity() {
    for (family, bytes) in FAMILIES {
        let mut h = Harness::new();
        let dwg = h.write(&format!("family-{family}.dwg"), bytes);
        let output = h.path(&format!("family-{family}.dxf"));
        let report = h.run(&format!(
            "OPEN path={}\nSAVE path={}\n",
            common::quoted(&dwg),
            common::quoted(&output)
        ));
        assert!(
            report.failure.is_none(),
            "the {family} family: {:?}",
            report.failure.as_ref().map(|f| f.error.code())
        );

        // The entities, the layer and the block of the file, as the saved drawing holds them.
        let saved = std::fs::read_to_string(&output).unwrap();
        let records = dxf_records(&saved);
        let holds = |kind: &str, code: i64, value: &str| {
            records
                .iter()
                .any(|r| r[0].1 == kind && value_of(r, code) == Some(value))
        };
        assert!(holds("LAYER", 2, "WALLS"), "the {family} family: layer");
        assert!(holds("LINE", 8, "WALLS"), "the {family} family: line");
        assert!(holds("INSERT", 2, "DOOR"), "the {family} family: insert");
        assert!(holds("BLOCK", 2, "DOOR"), "the {family} family: block");
        assert_eq!(
            records.iter().filter(|r| r[0].1 == "CIRCLE").count(),
            1,
            "the {family} family: the circle of the block"
        );

        // The fingerprint of the file is the drawing's, and the handle high-water mark is at least
        // the handle seed the file declares (its next free handle, less one).
        let snapshot = h.document.snapshot();
        let database = Database::of(&snapshot);
        let fingerprint = database.fingerprint().unwrap();
        assert!(
            fingerprint
                .to_braced()
                .eq_ignore_ascii_case(arc_io_dwg::testing::FINGERPRINT_GUID),
            "the {family} family: {}",
            fingerprint.to_braced()
        );
        let read =
            arc_io_dwg::read(bytes, &mut ReadOptions::with_limits(Limits::CONSTRAINED)).unwrap();
        let seed = read
            .drawing
            .header_variable("$HANDSEED")
            .and_then(|groups| groups.first())
            .and_then(Group::as_text)
            .and_then(|text| Handle::from_hex(text.trim()))
            .unwrap();
        assert!(
            database.top() >= seed.value() - 1,
            "the {family} family: {} is below the file's seed {}",
            database.top(),
            seed.value()
        );
    }
}

#[test]
fn a_dwg_file_of_a_newer_or_unknown_family_is_refused_without_touching_it() {
    for signature in [b"AC1042", b"AC9999"] {
        let mut bytes = FAMILIES[2].1.to_vec();
        bytes[..6].copy_from_slice(signature);
        let mut h = Harness::new();
        let path = h.write("newer.dwg", &bytes);
        let before = h.document.snapshot().revision();
        let report = h.run(&format!("OPEN path={}\n", common::quoted(&path)));
        let failure = report
            .failure
            .expect("a family the reader lacks is refused");
        assert_eq!(
            failure.error.code(),
            "io.dwg.version_unsupported",
            "{}",
            String::from_utf8_lossy(signature)
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "the file is not touched"
        );
        assert_eq!(
            h.document.snapshot().revision(),
            before,
            "the document stays empty"
        );
    }
}

#[test]
fn hostile_dwg_input_is_a_typed_error_and_never_a_panic() {
    let bytes = FAMILIES[2].1;
    // Every cut of the file: the reader refuses it with a code of its own or reads what it can.
    let mut lengths = Vec::new();
    let mut length = 1;
    while length < bytes.len() {
        lengths.push(length);
        length *= 2;
    }
    for length in lengths {
        let mut options = ReadOptions::with_limits(Limits::CONSTRAINED);
        match arc_io_dwg::read(&bytes[..length], &mut options) {
            Ok(_) => {}
            Err(error) => assert!(
                error.code().starts_with("io."),
                "cut at {length}: {}",
                error.code()
            ),
        }
    }
    // One flipped byte per case from a fixed generator: a reading or a code of the reader, never a
    // panic. The count stays small enough for every run to finish in a moment.
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    for case in 0..16 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let offset = usize::try_from(state % bytes.len() as u64).unwrap();
        let mut mutated = bytes.to_vec();
        mutated[offset] ^= 0xFF;
        let mut options = ReadOptions::with_limits(Limits::CONSTRAINED);
        if let Err(error) = arc_io_dwg::read(&mutated, &mut options) {
            assert!(
                error.code().starts_with("io."),
                "mutation {case}: {}",
                error.code()
            );
        }
    }
    // A file cut inside its header reaches the command as a refusal, and the document stays empty.
    let mut h = Harness::new();
    let path = h.write("cut.dwg", &bytes[..16]);
    let before = h.document.snapshot().revision();
    let report = h.run(&format!("OPEN path={}\n", common::quoted(&path)));
    let failure = report.failure.expect("a cut file is refused");
    assert!(
        failure.error.code().starts_with("io.dwg."),
        "{}",
        failure.error.code()
    );
    assert_eq!(h.document.snapshot().revision(), before);
}
