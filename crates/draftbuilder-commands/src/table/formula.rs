//! Formulas as they are typed into a cell, turned into the expression language of the foundation: function
//! names in any case, ranges such as `B2:B9`, and `SUM`, `AVERAGE` and `COUNT` over arguments and ranges; and
//! the formulas of a table after a row or a column of it came or went.

use std::collections::HashSet;
use std::fmt::Write as _;

use arc_base::{Error, Result};
use arc_draft::table::{Content, MAX_CELLS, Table, cell_name, parse_cell};

/// The expression of the formula typed as `text`, without the `=`. What this does not know stays as it is
/// typed, and the validation of the table judges it.
pub(super) fn expression(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // The open brackets: how each one ends, and where the arguments of an average start.
    let mut open: Vec<(&str, Option<usize>)> = Vec::new();
    let mut rest = text.trim();
    while let Some(c) = rest.chars().next() {
        let word = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let taken = if c == '"' {
            let end = quoted(rest);
            out.push_str(&rest[..end]);
            end
        } else if c == '(' {
            open.push((")", None));
            out.push(c);
            1
        } else if c == ')' {
            let (end, average) = open.pop().unwrap_or((")", None));
            let list = average
                .and_then(|start| out.get(start..))
                .map(str::to_owned);
            out.push_str(end);
            if let Some(list) = list {
                let _ = write!(out, " / len([{list}]))");
            }
            1
        } else if word == 0 {
            out.push(c);
            c.len_utf8()
        } else if c.is_ascii_digit() {
            // A number, or a number with a unit.
            out.push_str(&rest[..word]);
            word
        } else if let Some((cells, taken)) = range(rest, word) {
            out.push_str(&cells);
            taken
        } else if rest[word..].starts_with('(') {
            let name = rest[..word].to_ascii_lowercase();
            // A list that is typed as one stays the only argument.
            let listed = rest[word + 1..].trim_start().starts_with('[');
            match name.as_str() {
                "sum" if !listed => {
                    out.push_str("sum([");
                    open.push(("])", None));
                }
                "count" if !listed => {
                    out.push_str("len([");
                    open.push(("])", None));
                }
                "average" if !listed => {
                    out.push_str("(sum([");
                    open.push(("])", Some(out.len())));
                }
                _ => {
                    out.push_str(&name);
                    out.push('(');
                    open.push((")", None));
                }
            }
            word + 1
        } else {
            out.push_str(&rest[..word]);
            word
        };
        rest = &rest[taken..];
    }
    out
}

/// The cells of the range that `text` starts with, whose first cell has `word` bytes, and its length.
fn range(text: &str, word: usize) -> Option<(String, usize)> {
    let (first, other) = (&text[..word], text[word..].strip_prefix(':')?);
    let end = other
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(other.len());
    let cell = |name: &str| parse_cell(&name.to_ascii_uppercase());
    let ((r0, c0), (r1, c1)) = (cell(first)?, cell(&other[..end])?);
    let (rows, columns) = (r0.min(r1)..=r0.max(r1), c0.min(c1)..=c0.max(c1));
    let count = (r0.abs_diff(r1) + 1).checked_mul(c0.abs_diff(c1) + 1)?;
    if count > MAX_CELLS {
        return None;
    }
    let names: Vec<String> = rows
        .flat_map(|row| columns.clone().map(move |column| cell_name(row, column)))
        .collect();
    Some((names.join(", "), word + 1 + end))
}

/// The length of the text in quotes, with `\"` in it, that `text` starts with.
fn quoted(text: &str) -> usize {
    let mut escaped = false;
    let end = text.char_indices().skip(1).find(|(_, c)| {
        let ends = *c == '"' && !escaped;
        escaped = *c == '\\' && !escaped;
        ends
    });
    end.map_or(text.len(), |(i, _)| i + 1)
}

/// A row or a column that came or went.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shift {
    /// Whether it is a row.
    pub(super) row: bool,
    /// Its index.
    pub(super) at: usize,
    /// Whether it came.
    pub(super) added: bool,
}

type Cell = (usize, usize);

impl Shift {
    fn index(self, cell: Cell) -> usize {
        if self.row { cell.0 } else { cell.1 }
    }

    fn with(self, cell: Cell, index: usize) -> Cell {
        if self.row {
            (index, cell.1)
        } else {
            (cell.0, index)
        }
    }

    /// Where `cell` is now, `None` when it went.
    fn moved(self, cell: Cell) -> Option<Cell> {
        let index = self.index(cell);
        if index < self.at {
            return Some(cell);
        }
        if self.added {
            return Some(self.with(cell, index + 1));
        }
        (index > self.at).then(|| self.with(cell, index - 1))
    }
}

/// A piece of an expression: its text, the cell it names and the list it is an item of.
struct Piece<'a> {
    text: &'a str,
    cell: Option<Cell>,
    list: Option<usize>,
}

/// The pieces of `expression`. A list is `[...]` or the arguments of `min` and `max`.
fn pieces(expression: &str) -> Vec<Piece<'_>> {
    let mut out: Vec<Piece<'_>> = Vec::new();
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut rest = expression;
    while let Some(c) = rest.chars().next() {
        let word = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let taken = match c {
            '"' => quoted(rest),
            _ if word == 0 => c.len_utf8(),
            _ => word,
        };
        let (text, after) = rest.split_at(taken);
        if matches!(c, ')' | ']') {
            open.pop();
        }
        out.push(Piece {
            text,
            cell: parse_cell(text).filter(|_| !after.starts_with('(')),
            list: open.last().copied().flatten(),
        });
        if matches!(c, '(' | '[') {
            let called = out.len().checked_sub(2).and_then(|i| out.get(i));
            let list = c == '[' || called.is_some_and(|p| matches!(p.text, "min" | "max"));
            open.push(list.then_some(out.len()));
        }
        rest = after;
    }
    out
}

/// `expression` after the shift: every cell it names is named by its new place, a new row or column inside
/// the cells of a list joins the list, and one that went leaves it. `None` when it needs a cell that went.
fn shifted(expression: &str, shift: Shift) -> Option<String> {
    let pieces = pieces(expression);
    let listed: HashSet<(usize, Cell)> = pieces
        .iter()
        .filter_map(|p| Some((p.list?, p.cell?)))
        .collect();
    let mark = |i: Option<usize>| {
        let text = i.and_then(|i| pieces.get(i)).map_or("", |p| p.text);
        matches!(text, "," | ";" | "[" | "]" | "(" | ")")
    };
    let solid = |i: &usize| pieces.get(*i).is_some_and(|p| !p.text.trim().is_empty());
    let mut out = String::with_capacity(expression.len());
    let mut skip = 0;
    for (i, piece) in pieces.iter().enumerate() {
        if i < skip {
            continue;
        }
        let Some(cell) = piece.cell else {
            out.push_str(piece.text);
            continue;
        };
        let before = (0..i).rev().find(solid);
        let after = (i + 1..pieces.len()).find(solid);
        // An item of a list is a cell alone, not a part of a calculation.
        let item = piece.list.filter(|_| mark(before) && mark(after));
        let Some((row, column)) = shift.moved(cell) else {
            item?;
            // The item goes with the separator after it, or with the one before it when it is the last.
            let next = after.and_then(|i| pieces.get(i)).map(|p| p.text);
            if matches!(next, Some("," | ";")) {
                skip = after.map_or(0, |i| i + 1);
                skip = (skip..pieces.len()).find(solid).unwrap_or(skip);
            } else {
                out.truncate(out.trim_end().trim_end_matches([',', ';']).len());
            }
            continue;
        };
        let index = shift.index(cell);
        if let Some(list) = item
            && shift.added
            && index == shift.at
            && index > 0
            && listed.contains(&(list, shift.with(cell, index - 1)))
        {
            let _ = write!(out, "{}, ", cell_name(cell.0, cell.1));
        }
        out.push_str(&cell_name(row, column));
    }
    Some(out)
}

/// Rewrites the formulas of `table`, whose cells have moved already.
///
/// # Errors
///
/// `draft.table.formula_invalid` with the cell whose formula needs one that went.
pub(super) fn follow(table: &mut Table, shift: Shift) -> Result<()> {
    for cell in &mut table.cells {
        if let Content::Formula(formula) = &mut cell.content {
            *formula = shifted(formula, shift).ok_or_else(|| {
                Error::new(arc_draft::error::codes::TABLE_FORMULA_INVALID)
                    .with_arg("cell", cell_name(cell.row, cell.column))
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_formulas_become_expressions() {
        for (typed, wanted) in [
            ("B2 * 2 + 1.5", "B2 * 2 + 1.5"),
            ("SUM(B3:B5)", "sum([B3, B4, B5])"),
            ("sum(b3:A4; 7) / 2", "sum([A3, B3, A4, B4; 7]) / 2"),
            ("sum([A1, A2])", "sum([A1, A2])"),
            ("Max(A1:A2)", "max(A1, A2)"),
            ("COUNT(A1:A2)", "len([A1, A2])"),
            ("AVERAGE(A1, (A2))", "(sum([A1, (A2)]) / len([A1, (A2)]))"),
            (
                "AVERAGE(SUM(A1:A2), 3)",
                "(sum([sum([A1, A2]), 3]) / len([sum([A1, A2]), 3]))",
            ),
            (
                r#"concat("A1:B2 \" SUM(", A1)"#,
                r#"concat("A1:B2 \" SUM(", A1)"#,
            ),
            ("5 m2 + ş", "5 m2 + ş"),
            ("A1:", "A1:"),
            ("A1:ZZZ99999999", "A1:ZZZ99999999"),
            (") \"", ") \""),
        ] {
            assert_eq!(expression(typed), wanted, "{typed}");
        }
    }

    #[test]
    fn formulas_follow_the_rows_and_columns() {
        let row = |at, added| Shift {
            row: true,
            at,
            added,
        };
        let column = |at, added| Shift {
            row: false,
            at,
            added,
        };
        for (old, shift, new) in [
            // Inside a range the new row counts too, below it not.
            (
                "sum([B3, B4]) + B9",
                row(3, true),
                Some("sum([B3, B4, B5]) + B10"),
            ),
            ("sum([B3, B4])", row(4, true), Some("sum([B3, B4])")),
            ("sum([B3, B4])", row(2, true), Some("sum([B4, B5])")),
            (
                "max(A1, B1, A2, B2)",
                row(1, true),
                Some("max(A1, B1, A2, A3, B2, B3)"),
            ),
            ("sum([A1, B1])", column(1, true), Some("sum([A1, B1, C1])")),
            // One that went leaves a list; a calculation needs it.
            ("sum([B3, B4, B5])", row(2, false), Some("sum([B3, B4])")),
            ("sum([B3, B4, B5])", row(4, false), Some("sum([B3, B4])")),
            ("sum([B3, B4 * 2])", row(3, false), None),
            ("round(B3, 2)", row(2, false), None),
            ("B3 * C3", column(2, false), None),
            ("B3 * C3", column(0, false), Some("A3 * B3")),
            (
                r#"concat("B3", B3)"#,
                row(0, true),
                Some(r#"concat("B3", B4)"#),
            ),
        ] {
            assert_eq!(shifted(old, shift).as_deref(), new, "{old}");
        }
    }
}
