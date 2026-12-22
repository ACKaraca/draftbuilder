//! The one source of the tolerance that this crate compares drafting coordinates with.

use arc_base::Tolerance;

/// The tolerance of drafting coordinates. Its linear value is a number of drawing units, not of
/// meters: the geometry of a drawing is stored in drawing units.
// shortcut: the same value at every coordinate, take the coordinate magnitude once arc-base has it
// (ACKaraca/arc-core#155).
#[must_use]
pub const fn drafting() -> Tolerance {
    Tolerance::DEFAULT
}
