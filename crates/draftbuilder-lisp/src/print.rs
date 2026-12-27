//! The written form of values.

use std::fmt::Write;

use crate::reader::Symbols;
use crate::value::Value;

/// Lists nested deeper than this are written as three dots.
const MAX_NESTING: usize = 200;

/// The value as text: `quoted` writes strings so that they can be read again (`prin1`), otherwise
/// their characters are written as they are (`princ`).
#[must_use]
pub fn print(symbols: &Symbols, value: &Value, quoted: bool) -> String {
    let mut out = String::new();
    write(symbols, value, quoted, 0, &mut out);
    out
}

/// A real number with at most six significant digits, as `princ` writes it.
#[must_use]
pub fn short_real(value: f64) -> String {
    let size = value.abs();
    if size == 0.0 {
        return "0.0".to_owned();
    }
    if (1e-4..1e6).contains(&size) {
        // The digit count follows the number after rounding: 999999.5 has seven digits.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the exponent is between -4 and 6"
        )]
        let decimals = usize::try_from(5 - size.log10().floor() as i32).unwrap_or(0);
        let text = format!("{value:.decimals$}");
        let text = if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        };
        return if text.contains('.') {
            text
        } else {
            format!("{text}.0")
        };
    }
    let text = format!("{value:.5e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits = digits.trim_end_matches('0').trim_end_matches('.');
    let (sign, exponent) = exponent
        .strip_prefix('-')
        .map_or(('+', exponent), |rest| ('-', rest));
    format!("{digits}e{sign}{exponent:0>2}")
}

fn write_text(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{1b}' => out.push_str("\\e"),
            other => out.push(other),
        }
    }
    out.push('"');
}

fn write(symbols: &Symbols, value: &Value, quoted: bool, depth: usize, out: &mut String) {
    match value {
        Value::Nil => out.push_str("nil"),
        Value::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Real(n) => out.push_str(&short_real(*n)),
        Value::Text(text) if quoted => write_text(text.as_str(), out),
        Value::Text(text) => out.push_str(text.as_str()),
        Value::Symbol(symbol) => out.push_str(symbols.name(*symbol)),
        Value::Pair(_) if depth >= MAX_NESTING => out.push_str("..."),
        Value::Pair(_) => {
            out.push('(');
            let mut items = value.items();
            let mut first = true;
            for item in items.by_ref() {
                if !first {
                    out.push(' ');
                }
                first = false;
                write(symbols, item, quoted, depth + 1, out);
            }
            if items.rest().truthy() {
                out.push_str(" . ");
                write(symbols, items.rest(), quoted, depth + 1, out);
            }
            out.push(')');
        }
        Value::Builtin(function) => {
            let _ = write!(out, "#<function {}>", function.name);
        }
        Value::Special(form) => {
            let _ = write!(out, "#<form {}>", form.name);
        }
        Value::Lambda(_) => out.push_str("#<function>"),
        Value::Entity(id) => {
            let _ = write!(out, "<object {id}>");
        }
        Value::Set(objects) => {
            let _ = write!(out, "<selection of {}>", objects.borrow().items().len());
        }
        Value::File(_) => out.push_str("#<file>"),
        Value::Caught(text) => {
            let _ = write!(out, "#<error {text}>");
        }
    }
}
