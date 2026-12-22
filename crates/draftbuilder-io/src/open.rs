//! Reading a DXF file into the drawing database: what the neutral model says about the
//! drawing's identity and unit.
//!
//! Every value here comes from the file's header, so it is taken as hostile: a missing variable, a
//! value of another type, a value longer than the form allows or one that is not the number or GUID
//! it claims to be is ignored, and the caller falls back to its default. Nothing in this module
//! allocates the size the file asks for, recurses or panics.

use arc_draft::types::SpaceUnit;
use arc_draft_dxf::units::unit_of_code;
use arc_io_dxf::Drawing;
use draftbuilder_model::{Fingerprint, Handle};

/// The header variable that holds the fingerprint.
pub const FINGERPRINT_VARIABLE: &str = "$FINGERPRINTGUID";
/// The header variable that holds the version GUID.
pub const VERSION_VARIABLE: &str = "$VERSIONGUID";
/// The header variable that holds the next free handle.
pub const SEED_VARIABLE: &str = "$HANDSEED";
/// The header variable that holds the unit of the coordinates.
pub const UNIT_VARIABLE: &str = "$INSUNITS";

/// The longest header text any variable here can hold: a GUID in braces is 38 characters and a
/// handle is at most 16 digits. A longer value is neither, and is not copied out of the file.
pub const HEADER_TEXT_LIMIT: usize = 64;

/// The first text value of the header variable `name`, when it is short enough to be a GUID or a
/// handle. A longer value is skipped, so one oversized record cannot make the reader copy an
/// arbitrary amount of text, and a valid value after it is still found.
fn text_of(drawing: &Drawing, name: &str) -> Option<String> {
    drawing
        .header_variable(name)?
        .iter()
        .filter_map(arc_io_dxf::Group::as_text)
        .find(|text| text.len() <= HEADER_TEXT_LIMIT)
        .map(str::to_owned)
}

/// The fingerprint the file carries, `None` when it has none, or the null GUID, or text that is
/// not a GUID, or a value longer than [`HEADER_TEXT_LIMIT`].
#[must_use]
pub fn fingerprint_of(drawing: &Drawing) -> Option<Fingerprint> {
    Fingerprint::parse(&text_of(drawing, FINGERPRINT_VARIABLE)?)
}

/// The unit of the file's coordinates; unitless when the file declares none or an unknown one.
#[must_use]
pub fn unit_of(drawing: &Drawing) -> SpaceUnit {
    drawing
        .header_variable(UNIT_VARIABLE)
        .and_then(|values| {
            values.iter().find_map(|group| match group.value {
                arc_io_dxf::Value::Int(code) => Some(code),
                _ => None,
            })
        })
        .and_then(unit_of_code)
        .unwrap_or(SpaceUnit::Unitless)
}

/// The highest handle the file's header says it has used: the next free handle it declares,
/// less one; 0 when it declares none, a null handle or text that is not a handle.
#[must_use]
pub fn seed_top(drawing: &Drawing) -> u64 {
    text_of(drawing, SEED_VARIABLE)
        .and_then(|text| Handle::from_hex(text.trim()))
        .map_or(0, |handle| handle.value().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use arc_io_dxf::model::HeaderVariable;
    use arc_io_dxf::{Group, ReadOptions};

    use super::*;

    /// A drawing whose header holds `values` under `name`.
    fn with_variable(name: &str, values: Vec<Group>) -> Drawing {
        let mut drawing = Drawing::default();
        drawing.header.push(HeaderVariable {
            name: name.to_owned(),
            values,
        });
        drawing
    }

    /// The error code of reading `bytes` as DXF, `None` when the reader accepted them.
    fn read_error(bytes: &[u8]) -> Option<String> {
        let mut options = ReadOptions::with_limits(arc_base::Limits::CONSTRAINED);
        arc_io_dxf::read_stream(std::io::Cursor::new(bytes.to_vec()), &mut options)
            .err()
            .map(|error| error.code().to_owned())
    }

    /// A minimal R2000 file with one line, for the hostile-input checks.
    const R2000: &str = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1015\n  9\n$INSUNITS\n 70\n     4\n  9\n$HANDSEED\n  5\n1F\n  9\n$FINGERPRINTGUID\n  2\n{5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n  0\nLINE\n  5\n11\n  8\n0\n 10\n0.0\n 20\n0.0\n 30\n0.0\n 11\n10.0\n 21\n0.0\n 31\n0.0\n  0\nENDSEC\n  0\nEOF\n";

    #[test]
    fn the_helpers_read_a_file_through_the_neutral_model() {
        let mut options = ReadOptions::with_limits(arc_base::Limits::CONSTRAINED);
        let read = arc_io_dxf::read_stream(std::io::Cursor::new(R2000.as_bytes()), &mut options)
            .expect("the fixture is a valid file");
        assert_eq!(unit_of(&read.drawing), SpaceUnit::Millimeter);
        assert_eq!(seed_top(&read.drawing), 0x1E);
        assert_eq!(
            fingerprint_of(&read.drawing).map(Fingerprint::to_braced),
            Some("{5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}".to_owned())
        );
    }

    #[test]
    fn the_fingerprint_is_read_in_the_forms_files_use() {
        for text in [
            "{5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}",
            "5a1e0c4b-3d2f-4e6a-9b7c-1f2e3d4c5b6a",
            "  {5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}  ",
        ] {
            let drawing = with_variable(FINGERPRINT_VARIABLE, vec![Group::text(2, text)]);
            assert!(fingerprint_of(&drawing).is_some(), "{text}");
        }
    }

    #[test]
    fn a_null_or_malformed_fingerprint_is_not_one() {
        for text in [
            "{00000000-0000-0000-0000-000000000000}",
            "",
            "not a guid",
            "{5A1E0C4B-3D2F-4E6A-9B7C}",
            "{5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A",
            "{Z1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}",
        ] {
            let drawing = with_variable(FINGERPRINT_VARIABLE, vec![Group::text(2, text)]);
            assert!(fingerprint_of(&drawing).is_none(), "{text}");
        }
        assert!(fingerprint_of(&Drawing::default()).is_none());
    }

    #[test]
    fn a_value_longer_than_any_guid_is_not_copied_and_a_later_valid_one_is_used() {
        let long = "7".repeat(1_000_000);
        let drawing = with_variable(
            FINGERPRINT_VARIABLE,
            vec![
                Group::text(2, long),
                Group::text(2, "{5A1E0C4B-3D2F-4E6A-9B7C-1F2E3D4C5B6A}"),
            ],
        );
        assert!(fingerprint_of(&drawing).is_some());

        let only_long = with_variable(FINGERPRINT_VARIABLE, vec![Group::text(2, "7".repeat(4096))]);
        assert!(fingerprint_of(&only_long).is_none());
        assert_eq!(
            text_of(&only_long, FINGERPRINT_VARIABLE).as_deref(),
            None,
            "the oversized value is skipped"
        );
    }

    #[test]
    fn only_a_text_group_of_the_expected_length_counts() {
        let drawing = with_variable(
            FINGERPRINT_VARIABLE,
            vec![
                Group::int(2, 42),
                Group::double(2, 1.5),
                Group::text(2, "short"),
            ],
        );
        assert!(fingerprint_of(&drawing).is_none());
    }

    #[test]
    fn the_unit_is_the_declared_one_and_unitless_otherwise() {
        let millimeter = with_variable(UNIT_VARIABLE, vec![Group::int(70, 4)]);
        assert_eq!(unit_of(&millimeter), SpaceUnit::Millimeter);
        let inch = with_variable(UNIT_VARIABLE, vec![Group::int(70, 1)]);
        assert_eq!(unit_of(&inch), SpaceUnit::Inch);
        for values in [
            vec![Group::int(70, 0)],
            vec![Group::int(70, 99)],
            vec![Group::int(70, -1)],
            vec![Group::text(70, "4")],
            vec![Group::double(70, 4.0)],
            Vec::new(),
        ] {
            let drawing = with_variable(UNIT_VARIABLE, values);
            assert_eq!(unit_of(&drawing), SpaceUnit::Unitless);
        }
        assert_eq!(unit_of(&Drawing::default()), SpaceUnit::Unitless);
    }

    #[test]
    fn the_seed_is_the_one_declared_and_zero_otherwise() {
        for (text, top) in [
            ("1F", 0x1E),
            ("1f", 0x1E),
            (" 1F ", 0x1E),
            ("1", 0),
            ("0", 0),
            ("", 0),
            ("0FFFFFFFFFFFFFFFF", 0),
            ("FFFFFFFFFFFFFFFF", u64::MAX - 1),
            ("1FFFFFFFFFFFFFFFF", 0),
            ("not a handle", 0),
            ("   ", 0),
        ] {
            let drawing = with_variable(SEED_VARIABLE, vec![Group::text(5, text)]);
            assert_eq!(seed_top(&drawing), top, "{text:?}");
        }
        assert_eq!(seed_top(&Drawing::default()), 0);
    }

    #[test]
    fn a_header_of_many_and_oversized_values_does_not_panic_or_copy_them() {
        let mut values = Vec::new();
        for n in 0..1_000 {
            values.push(Group::text(1, format!("{n}").repeat(1_000)));
        }
        let mut drawing = with_variable(FINGERPRINT_VARIABLE, values);
        drawing.header.push(HeaderVariable {
            name: SEED_VARIABLE.to_owned(),
            values: vec![Group::text(5, "F".repeat(100_000))],
        });
        drawing.header.push(HeaderVariable {
            name: UNIT_VARIABLE.to_owned(),
            values: vec![Group::text(70, "4".repeat(100_000))],
        });
        assert!(fingerprint_of(&drawing).is_none());
        assert_eq!(seed_top(&drawing), 0);
        assert_eq!(unit_of(&drawing), SpaceUnit::Unitless);
    }

    #[test]
    fn a_variable_name_is_matched_without_regard_to_case() {
        let drawing = with_variable("$insunits", vec![Group::int(70, 4)]);
        assert_eq!(unit_of(&drawing), SpaceUnit::Millimeter);
    }

    #[test]
    fn truncated_and_mutated_files_are_a_typed_error_or_a_reading() {
        let bytes = R2000.as_bytes();
        // A cut inside a record is refused with a code of the reader.
        for length in [10, 64, 100, 141, 200, 250] {
            let code = read_error(&bytes[..length]).expect("a cut inside a record is refused");
            assert!(code.starts_with("io."), "{length}: {code}");
        }
        // A cut at a closed section boundary is read as far as the file goes. Both outcomes are
        // typed, neither panics, and every refusal carries a code of the reading side. The counts
        // are fixed by the fixture, so a change of behavior in the reader shows up here.
        let mut readings = 0;
        let mut refusals = 0;
        for length in 1..bytes.len() {
            match read_error(&bytes[..length]) {
                Some(code) => {
                    assert!(code.starts_with("io."), "{length}: {code}");
                    refusals += 1;
                }
                None => readings += 1,
            }
        }
        assert_eq!(
            (readings, refusals),
            (11, 271),
            "the fixture's cuts are read at its section boundaries and refused elsewhere"
        );
        // One flipped byte per case, from a fixed generator: a reading or a typed refusal, never a
        // panic. The case count stays small enough for every run to finish in a moment.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut accepted = 0;
        let mut refused = 0;
        for _ in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let offset = usize::try_from(state).unwrap_or(0) % bytes.len();
            let mut mutated = bytes.to_vec();
            mutated[offset] ^= 0xFF;
            match read_error(&mutated) {
                Some(code) => {
                    assert!(code.starts_with("io."), "{code}");
                    refused += 1;
                }
                None => accepted += 1,
            }
        }
        assert_eq!((accepted, refused), (26, 38), "a flipped byte per case");
    }

    #[test]
    fn input_beyond_the_limit_is_refused_before_it_is_read() {
        let mut options = ReadOptions::with_limits(arc_base::Limits {
            input_bytes: 8,
            ..arc_base::Limits::CONSTRAINED
        });
        let error = arc_io_dxf::read_stream(std::io::Cursor::new(R2000.as_bytes()), &mut options)
            .expect_err("an oversized input is refused");
        assert_eq!(error.code(), "io.limit_exceeded");
    }
}
