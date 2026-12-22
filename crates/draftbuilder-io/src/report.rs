//! Product items in a loss report.
//!
//! Counts arrive from file content, so they are added with a bound: the summary saturates at
//! `u64::MAX` instead of wrapping, and an occurrence count is written as an integer, clamped to
//! `i64::MAX`. Adding items to a report never panics.

use std::collections::BTreeMap;

use arc_io_dxf::Outcome;
use arc_io_dxf::loss::{Argument, LossItem, LossReport, Reason};

/// Adds an item for `count` occurrences of `reason` on records of `kind`, and counts them in the
/// summary. Nothing is added for a count of 0.
pub fn note(report: &mut LossReport, reason: Reason, kind: &str, count: u64) {
    if count == 0 {
        return;
    }
    report.items.push(LossItem {
        outcome: reason.outcome,
        severity: reason.severity,
        source_id: None,
        record_kind: Some(kind.to_owned()),
        object_id: None,
        reason: reason.code.to_owned(),
        message_id: reason.message_id.to_owned(),
        arguments: BTreeMap::from([(
            "count".to_owned(),
            Argument::Int(i64::try_from(count).unwrap_or(i64::MAX)),
        )]),
    });
    let summary = &mut report.summary;
    let counter = match reason.outcome {
        Outcome::Mapped => &mut summary.mapped,
        Outcome::Approximated => &mut summary.approximated,
        Outcome::Preserved => &mut summary.preserved,
        Outcome::Dropped => &mut summary.dropped,
        Outcome::Failed => &mut summary.failed,
    };
    *counter = counter.saturating_add(count);
}

/// Adds the counts and items of `other` (the report of writing) to `report`.
pub fn merge(report: &mut LossReport, other: &LossReport) {
    report.items.extend(other.items.iter().cloned());
    report.truncated |= other.truncated;
    let summary = &mut report.summary;
    summary.mapped = summary.mapped.saturating_add(other.summary.mapped);
    summary.approximated = summary
        .approximated
        .saturating_add(other.summary.approximated);
    summary.preserved = summary.preserved.saturating_add(other.summary.preserved);
    summary.dropped = summary.dropped.saturating_add(other.summary.dropped);
    summary.failed = summary.failed.saturating_add(other.summary.failed);
}

#[cfg(test)]
mod tests {
    use arc_io_dxf::loss::{Direction, LossHeader, LossReport, LossSummary, Severity};

    use super::*;
    use crate::error::{FINGERPRINT_ASSIGNED, HEADER_VALUE_CLAMPED, HEADER_VALUE_IGNORED};

    fn empty() -> LossReport {
        LossReport {
            header: LossHeader::new("dxf", "2018", Direction::Import, None),
            summary: LossSummary::default(),
            items: Vec::new(),
            truncated: false,
        }
    }

    #[test]
    fn a_count_of_zero_adds_nothing() {
        let mut report = empty();
        note(&mut report, FINGERPRINT_ASSIGNED, "drawing", 0);
        assert!(report.items.is_empty());
        assert_eq!(report.summary.mapped, 0);
    }

    #[test]
    fn an_item_carries_the_reason_the_kind_and_the_count() {
        let mut report = empty();
        note(&mut report, HEADER_VALUE_IGNORED, "header", 3);
        let item = report.items.first().expect("one item");
        assert_eq!(item.reason, HEADER_VALUE_IGNORED.code);
        assert_eq!(item.message_id, HEADER_VALUE_IGNORED.message_id);
        assert_eq!(item.outcome, Outcome::Dropped);
        assert_eq!(item.severity, Severity::Warning);
        assert_eq!(item.record_kind.as_deref(), Some("header"));
        assert_eq!(
            item.arguments.get("count"),
            Some(&Argument::Int(3)),
            "the count is the argument"
        );
        assert_eq!(report.summary.dropped, 3);
    }

    #[test]
    fn the_summary_counts_the_outcome_of_the_reason() {
        let mut report = empty();
        note(&mut report, FINGERPRINT_ASSIGNED, "drawing", 1);
        note(&mut report, HEADER_VALUE_CLAMPED, "header", 2);
        note(&mut report, HEADER_VALUE_IGNORED, "header", 3);
        assert_eq!(report.summary.mapped, 1);
        assert_eq!(report.summary.approximated, 2);
        assert_eq!(report.summary.dropped, 3);
        assert_eq!(report.summary.preserved, 0);
        assert_eq!(report.summary.failed, 0);
    }

    #[test]
    fn a_count_beyond_the_integer_range_is_written_at_the_bound() {
        let mut report = empty();
        note(&mut report, HEADER_VALUE_IGNORED, "header", u64::MAX);
        let item = report.items.first().expect("one item");
        assert_eq!(item.arguments.get("count"), Some(&Argument::Int(i64::MAX)));
        assert_eq!(report.summary.dropped, u64::MAX);
    }

    #[test]
    fn counts_saturate_instead_of_wrapping() {
        let mut report = empty();
        note(&mut report, HEADER_VALUE_IGNORED, "header", u64::MAX);
        note(&mut report, HEADER_VALUE_IGNORED, "header", u64::MAX);
        assert_eq!(report.summary.dropped, u64::MAX);
    }

    #[test]
    fn merging_adds_items_counts_and_the_truncation_mark() {
        let mut report = empty();
        note(&mut report, FINGERPRINT_ASSIGNED, "drawing", 1);
        let mut other = empty();
        note(&mut other, HEADER_VALUE_IGNORED, "header", 2);
        other.truncated = true;
        merge(&mut report, &other);
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.summary.mapped, 1);
        assert_eq!(report.summary.dropped, 2);
        assert!(report.truncated);
    }

    #[test]
    fn merging_saturates_instead_of_wrapping() {
        let mut report = empty();
        report.summary.mapped = u64::MAX;
        report.summary.failed = u64::MAX - 1;
        let mut other = empty();
        other.summary.mapped = 10;
        other.summary.failed = 10;
        merge(&mut report, &other);
        assert_eq!(report.summary.mapped, u64::MAX);
        assert_eq!(report.summary.failed, u64::MAX);
    }

    #[test]
    fn a_report_with_a_large_summary_is_merged_without_panicking() {
        let mut report = empty();
        report.summary = LossSummary {
            mapped: u64::MAX,
            approximated: u64::MAX,
            preserved: u64::MAX,
            dropped: u64::MAX,
            failed: u64::MAX,
        };
        let other = report.clone();
        merge(&mut report, &other);
        assert_eq!(report.summary.mapped, u64::MAX);
        assert_eq!(report.summary.failed, u64::MAX);
    }
}
