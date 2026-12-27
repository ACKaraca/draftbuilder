//! Strings, and numbers written as strings.

use crate::drawing::setting;
use crate::error::{Error, LIMIT, Result, VALUE};
use crate::eval::{Builtin, Interpreter, MANY, builtin};
use crate::files::write;
use crate::numbers::{real, whole};
use crate::reader::parse_number;
use crate::value::{Value, number};

/// The longest string a function makes, in bytes.
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// The most decimals a number is written with.
const MAX_DECIMALS: i32 = 16;

/// The characters of an argument that must be a string.
pub(crate) fn text<'v>(i: &Interpreter<'_>, function: &str, value: &'v Value) -> Result<&'v str> {
    match value {
        Value::Text(text) => Ok(text.as_str()),
        other => Err(i.wrong(function, "a string", other)),
    }
}

fn join(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let parts = a
        .iter()
        .map(|part| text(i, "STRCAT", part))
        .collect::<Result<Vec<_>>>()?;
    let size: usize = parts.iter().map(|part| part.len()).sum();
    if size > MAX_BYTES {
        return Err(Error::new(LIMIT, "STRCAT: the string is too long"));
    }
    Ok(Value::text(parts.concat()))
}

fn length(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut count = 0;
    for part in a {
        count += text(i, "STRLEN", part)?.chars().count();
    }
    Ok(Value::Int(i32::try_from(count).unwrap_or(i32::MAX)))
}

/// A count or a position: a whole number from 0.
fn index(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<usize> {
    usize::try_from(whole(i, function, value)?)
        .map_err(|_| i.wrong(function, "a whole number from 0", value))
}

fn part(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let start = index(i, "SUBSTR", &a[1])?
        .checked_sub(1)
        .ok_or_else(|| i.wrong("SUBSTR", "a position from 1", &a[1]))?;
    let count = match a.get(2) {
        Some(Value::Nil) | None => usize::MAX,
        Some(count) => index(i, "SUBSTR", count)?,
    };
    let chars = text(i, "SUBSTR", &a[0])?.chars().skip(start).take(count);
    Ok(Value::text(chars.collect::<String>()))
}

fn change_case(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let text = text(i, "STRCASE", &a[0])?;
    Ok(Value::text(if a.get(1).is_some_and(Value::truthy) {
        text.to_lowercase()
    } else {
        text.to_uppercase()
    }))
}

fn character_code(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let first = text(i, "ASCII", &a[0])?.chars().next().unwrap_or('\0');
    Ok(Value::Int(u32::from(first).cast_signed()))
}

fn character(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let code = whole(i, "CHR", &a[0])?;
    let found = u32::try_from(code).ok().and_then(char::from_u32);
    found
        .map(|c| Value::text(c.to_string()))
        .ok_or_else(|| i.wrong("CHR", "a character code", &a[0]))
}

/// The longest start of `text` that is a number; 0 when there is none.
fn leading_number(text: &str) -> Value {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')))
        .unwrap_or(text.len());
    // Only the last few characters can be wrong, as in `2.5e` or `3-`; a long run is no number.
    (0..=end)
        .rev()
        .take(400)
        .find_map(|end| parse_number(text.get(..end)?))
        .unwrap_or(Value::Int(0))
}

fn to_whole(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let value = number(&leading_number(text(i, "ATOI", &a[0])?)).unwrap_or(0.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a number out of range becomes the nearest whole number"
    )]
    Ok(Value::Int(value.trunc() as i32))
}

fn to_real(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let value = number(&leading_number(text(i, "ATOF", &a[0])?)).unwrap_or(0.0);
    Ok(Value::Real(value))
}

fn whole_to_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::text(whole(i, "ITOA", &a[0])?.to_string()))
}

/// The unit mode and the decimals of `RTOS` and `ANGTOS`: the arguments, or the settings of the
/// drawing.
fn style(
    i: &mut Interpreter<'_>,
    function: &str,
    a: &[Value],
    settings: [&str; 2],
) -> Result<(i32, usize)> {
    let mut found = [0_i32; 2];
    for (slot, name) in settings.into_iter().enumerate() {
        let value = match a.get(slot + 1) {
            Some(Value::Nil) | None => setting(i, name)?,
            Some(value) => value.clone(),
        };
        found[slot] = whole(i, function, &value)?;
    }
    let decimals = usize::try_from(found[1].clamp(0, MAX_DECIMALS)).unwrap_or(0);
    Ok((found[0], decimals))
}

fn unit_mode(function: &str, mode: i32) -> Error {
    Error::new(
        VALUE,
        format!("{function}: unit mode {mode} is not supported"),
    )
}

/// `value` with `decimals`; minus zero is written without a sign.
fn decimal(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if text
        .trim_start_matches('-')
        .chars()
        .all(|c| matches!(c, '0' | '.'))
    {
        return text.trim_start_matches('-').to_owned();
    }
    text
}

fn real_to_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let value = real(i, "RTOS", &a[0])?;
    let (mode, decimals) = style(i, "RTOS", a, ["LUNITS", "LUPREC"])?;
    match mode {
        1 => {
            let text = format!("{value:.decimals$E}");
            let (digits, exponent) = text.split_once('E').unwrap_or((&text, "0"));
            let (sign, exponent) = exponent
                .strip_prefix('-')
                .map_or(('+', exponent), |rest| ('-', rest));
            Ok(Value::text(format!("{digits}E{sign}{exponent:0>2}")))
        }
        2 => Ok(Value::text(decimal(value, decimals))),
        other => Err(unit_mode("RTOS", other)),
    }
}

fn angle_to_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let value = real(i, "ANGTOS", &a[0])?.rem_euclid(std::f64::consts::TAU);
    let (mode, decimals) = style(i, "ANGTOS", a, ["AUNITS", "AUPREC"])?;
    let turn = |size: f64| {
        let text = decimal(value / std::f64::consts::TAU * size, decimals);
        // An angle just below a full turn may round up to it.
        if text.parse::<f64>().is_ok_and(|n| n >= size) {
            decimal(0.0, decimals)
        } else {
            text
        }
    };
    match mode {
        0 => Ok(Value::text(turn(360.0))),
        2 => Ok(Value::text(format!("{}g", turn(400.0)))),
        3 => Ok(Value::text(format!("{}r", decimal(value, decimals)))),
        other => Err(unit_mode("ANGTOS", other)),
    }
}

fn search(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let pattern = text(i, "VL-STRING-SEARCH", &a[0])?;
    let whole = text(i, "VL-STRING-SEARCH", &a[1])?;
    let skip = match a.get(2) {
        Some(skip) => index(i, "VL-STRING-SEARCH", skip)?,
        None => 0,
    };
    let Some(start) = whole
        .char_indices()
        .map(|(at, _)| at)
        .chain([whole.len()])
        .nth(skip)
    else {
        return Ok(Value::Nil);
    };
    let found = whole
        .get(start..)
        .and_then(|rest| rest.find(pattern))
        .and_then(|at| whole.get(..start + at))
        .and_then(|before| i32::try_from(before.chars().count()).ok());
    Ok(found.map_or(Value::Nil, Value::Int))
}

fn substitute(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let name = "VL-STRING-SUBST";
    let (new, old) = (text(i, name, &a[0])?, text(i, name, &a[1])?);
    let whole = text(i, name, &a[2])?;
    if whole.len() + new.len() > MAX_BYTES {
        return Err(Error::new(LIMIT, format!("{name}: the string is too long")));
    }
    Ok(Value::text(whole.replacen(old, new, 1)))
}

/// The characters to trim: a string, or a list of character codes.
fn trimmed(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<Vec<char>> {
    match value {
        Value::Text(text) => Ok(text.as_str().chars().collect()),
        Value::Pair(_) => value
            .items()
            .map(|code| {
                let code = whole(i, function, code)?;
                u32::try_from(code)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| i.wrong(function, "character codes", value))
            })
            .collect(),
        other => Err(i.wrong(function, "a string", other)),
    }
}

fn trim(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let set = trimmed(i, "VL-STRING-TRIM", &a[0])?;
    let whole = text(i, "VL-STRING-TRIM", &a[1])?;
    Ok(Value::text(whole.trim_matches(set.as_slice())))
}

fn trim_left(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let set = trimmed(i, "VL-STRING-LEFT-TRIM", &a[0])?;
    let whole = text(i, "VL-STRING-LEFT-TRIM", &a[1])?;
    Ok(Value::text(whole.trim_start_matches(set.as_slice())))
}

fn trim_right(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let set = trimmed(i, "VL-STRING-RIGHT-TRIM", &a[0])?;
    let whole = text(i, "VL-STRING-RIGHT-TRIM", &a[1])?;
    Ok(Value::text(whole.trim_end_matches(set.as_slice())))
}

/// A part of a wildcard pattern.
enum Part {
    /// Any run of characters (`*`).
    Run,
    /// One character: any (`?`), a digit (`#`), a letter (`@`), neither (`.`), or itself.
    Any,
    Digit,
    Letter,
    Other,
    Same(char),
    /// One of these ranges, or none of them.
    Set(Vec<(char, char)>, bool),
}

impl Part {
    fn accepts(&self, c: char) -> bool {
        match self {
            Self::Run | Self::Any => true,
            Self::Digit => c.is_ascii_digit(),
            Self::Letter => c.is_alphabetic(),
            Self::Other => !c.is_alphanumeric(),
            Self::Same(same) => *same == c,
            Self::Set(ranges, wanted) => {
                ranges.iter().any(|(from, to)| (*from..=*to).contains(&c)) == *wanted
            }
        }
    }
}

/// The patterns of a comma-separated list, each with whether a match is wanted (`~` in front turns it
/// round).
fn patterns(text: &str) -> Vec<(Vec<Part>, bool)> {
    let mut all = Vec::new();
    let mut parts = Vec::new();
    let mut wanted = true;
    let mut chars = text.chars().peekable();
    let mut first = true;
    while let Some(c) = chars.next() {
        match c {
            ',' => {
                all.push((std::mem::take(&mut parts), wanted));
                wanted = true;
                first = true;
                continue;
            }
            '~' if first => wanted = false,
            '*' => parts.push(Part::Run),
            '?' => parts.push(Part::Any),
            '#' => parts.push(Part::Digit),
            '@' => parts.push(Part::Letter),
            '.' => parts.push(Part::Other),
            '`' => parts.extend(chars.next().map(Part::Same)),
            '[' => {
                let inside = chars.next_if_eq(&'~').is_none();
                let mut ranges = Vec::new();
                while let Some(from) = chars.next().filter(|c| *c != ']') {
                    let from = if from == '`' {
                        chars.next().unwrap_or(from)
                    } else {
                        from
                    };
                    let mut ahead = chars.clone();
                    let to = (ahead.next() == Some('-'))
                        .then(|| ahead.next().filter(|c| *c != ']'))
                        .flatten();
                    if to.is_some() {
                        chars = ahead;
                    }
                    ranges.push((from, to.unwrap_or(from)));
                }
                parts.push(Part::Set(ranges, inside));
            }
            other => parts.push(Part::Same(other)),
        }
        first = false;
    }
    all.push((parts, wanted));
    all
}

/// Whether `text` matches the whole pattern.
fn fits(parts: &[Part], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where to go on after a run: the part behind it, and the first character it did not take yet.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        match parts.get(p) {
            Some(Part::Run) => {
                p += 1;
                retry = Some((p, t));
            }
            Some(part) if part.accepts(text[t]) => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((behind, taken)) = retry else {
                    return false;
                };
                p = behind;
                t = taken + 1;
                retry = Some((behind, t));
            }
        }
    }
    parts[p..].iter().all(|part| matches!(part, Part::Run))
}

/// Whether `text` matches one of the comma-separated wildcard patterns.
#[must_use]
pub fn wildcard(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    patterns(pattern)
        .iter()
        .any(|(parts, wanted)| fits(parts, &text) == *wanted)
}

fn matches(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let found = wildcard(text(i, "WCMATCH", &a[0])?, text(i, "WCMATCH", &a[1])?);
    Ok(i.truth(found))
}

fn princ_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::text(i.print(&a[0], false)))
}

fn prin1_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::text(i.print(&a[0], true)))
}

/// Prints the first argument, to the file that the second one names, and returns it. Without an argument it returns the symbol that prints as
/// nothing, so that a routine that ends with it shows no value.
fn show(i: &mut Interpreter<'_>, function: &str, a: &[Value], quoted: bool) -> Result<Value> {
    match a.first() {
        Some(value) => {
            let text = i.print(value, quoted);
            write(i, function, &text, a.get(1))?;
            Ok(value.clone())
        }
        None => i.symbols.intern("").map(Value::Symbol),
    }
}

fn princ(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    show(i, "PRINC", a, false)
}

fn prin1(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    show(i, "PRIN1", a, true)
}

fn print_line(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    if let Some(value) = a.first() {
        let text = format!("\n{} ", i.print(value, true));
        write(i, "PRINT", &text, a.get(1))?;
        return Ok(value.clone());
    }
    Ok(Value::Nil)
}

fn prompt(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let text = text(i, "PROMPT", &a[0])?;
    i.host.print(text)?;
    Ok(Value::Nil)
}

fn new_line(i: &mut Interpreter<'_>, _: &[Value]) -> Result<Value> {
    i.host.print("\n")?;
    Ok(Value::Nil)
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("STRCAT", 0, MANY, join),
    builtin("STRLEN", 0, MANY, length),
    builtin("SUBSTR", 2, 3, part),
    builtin("STRCASE", 1, 2, change_case),
    builtin("ASCII", 1, 1, character_code),
    builtin("CHR", 1, 1, character),
    builtin("ATOI", 1, 1, to_whole),
    builtin("ATOF", 1, 1, to_real),
    builtin("ITOA", 1, 1, whole_to_text),
    builtin("RTOS", 1, 3, real_to_text),
    builtin("ANGTOS", 1, 3, angle_to_text),
    builtin("WCMATCH", 2, 2, matches),
    builtin("VL-STRING-SEARCH", 2, 3, search),
    builtin("VL-STRING-SUBST", 3, 3, substitute),
    builtin("VL-STRING-TRIM", 2, 2, trim),
    builtin("VL-STRING-LEFT-TRIM", 2, 2, trim_left),
    builtin("VL-STRING-RIGHT-TRIM", 2, 2, trim_right),
    builtin("VL-PRINC-TO-STRING", 1, 1, princ_text),
    builtin("VL-PRIN1-TO-STRING", 1, 1, prin1_text),
    builtin("PRINC", 0, 2, princ),
    builtin("PRIN1", 0, 2, prin1),
    builtin("PRINT", 0, 2, print_line),
    builtin("PROMPT", 1, 1, prompt),
    builtin("TERPRI", 0, 0, new_line),
];
