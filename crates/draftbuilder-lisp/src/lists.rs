//! Lists.

use crate::error::{Error, Result, VALUE};
use crate::eval::{Builtin, Interpreter, MANY, builtin};
use crate::numbers::{real, whole};
use crate::value::{Value, equal, same_atom};

/// The items of an argument that must be a list.
fn items(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<Vec<Value>> {
    match value {
        Value::Nil | Value::Pair(_) => Ok(value.items().cloned().collect()),
        other => Err(i.wrong(function, "a list", other)),
    }
}

/// Refuses an argument that is not a list, without copying it.
fn check(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<()> {
    match value {
        Value::Nil | Value::Pair(_) => Ok(()),
        other => Err(i.wrong(function, "a list", other)),
    }
}

/// Follows `steps` (the letters between `C` and `R`) from the last to the first.
fn follow(i: &Interpreter<'_>, name: &str, value: &Value) -> Result<Value> {
    let steps = name.trim_start_matches('C').trim_end_matches('R');
    let mut at = value;
    for step in steps.chars().rev() {
        at = match at {
            Value::Nil => return Ok(Value::Nil),
            Value::Pair(pair) if step == 'A' => &pair.car,
            Value::Pair(pair) => &pair.cdr,
            _ => return Err(i.wrong(name, "a list", value)),
        };
    }
    Ok(at.clone())
}

fn cons(_: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::pair(a[0].clone(), a[1].clone()))
}

fn list(_: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::list(a.iter().cloned()))
}

fn append(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let Some((last, lists)) = a.split_last() else {
        return Ok(Value::Nil);
    };
    let mut all = Vec::new();
    for list in lists {
        all.extend(items(i, "APPEND", list)?);
    }
    check(i, "APPEND", last)?;
    Ok(Value::list_with(all.into_iter(), last.clone()))
}

fn reverse(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "REVERSE", &a[0])?;
    Ok(a[0]
        .items()
        .fold(Value::Nil, |rest, item| Value::pair(item.clone(), rest)))
}

fn length(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "LENGTH", &a[0])?;
    Ok(Value::Int(
        i32::try_from(a[0].items().count()).unwrap_or(i32::MAX),
    ))
}

fn nth(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let index = whole(i, "NTH", &a[0])?;
    check(i, "NTH", &a[1])?;
    let index = usize::try_from(index).map_err(|_| i.wrong("NTH", "a position from 0", &a[0]))?;
    Ok(a[1].items().nth(index).cloned().unwrap_or(Value::Nil))
}

fn last(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "LAST", &a[0])?;
    Ok(a[0].items().last().cloned().unwrap_or(Value::Nil))
}

fn member(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "MEMBER", &a[1])?;
    let mut items = a[1].items();
    loop {
        let here = items.rest();
        match items.next() {
            Some(item) if equal(item, &a[0], 0.0) => return Ok(here.clone()),
            Some(_) => {}
            None => return Ok(Value::Nil),
        }
    }
}

fn assoc(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "ASSOC", &a[1])?;
    let found = a[1]
        .items()
        .find(|item| matches!(item, Value::Pair(pair) if equal(&pair.car, &a[0], 0.0)));
    Ok(found.cloned().unwrap_or(Value::Nil))
}

fn substitute(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let list = items(i, "SUBST", &a[2])?;
    Ok(Value::list(list.into_iter().map(|item| {
        if equal(&item, &a[1], 0.0) {
            a[0].clone()
        } else {
            item
        }
    })))
}

fn null(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(!a[0].truthy()))
}

fn atom(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(!matches!(a[0], Value::Pair(_))))
}

fn list_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(matches!(a[0], Value::Pair(_) | Value::Nil)))
}

fn pair_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(matches!(a[0], Value::Pair(_))))
}

fn list_length(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "VL-LIST-LENGTH", &a[0])?;
    let mut items = a[0].items();
    let count = items.by_ref().count();
    Ok(if items.rest().truthy() {
        Value::Nil
    } else {
        Value::Int(i32::try_from(count).unwrap_or(i32::MAX))
    })
}

fn eq(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(same_atom(&a[0], &a[1], 0.0)))
}

fn equal_values(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let fuzz = match a.get(2) {
        Some(fuzz) => real(i, "EQUAL", fuzz)?.abs(),
        None => 0.0,
    };
    Ok(i.truth(equal(&a[0], &a[1], fuzz)))
}

/// Merges two sorted halves with the comparison of the routine.
fn merge(
    i: &mut Interpreter<'_>,
    before: &Value,
    left: Vec<Value>,
    right: Vec<Value>,
) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(l), Some(r)) = (left.peek(), right.peek()) {
        i.check()?;
        let args = vec![r.clone(), l.clone()];
        let next = if i.apply(before, args)?.truthy() {
            right.next()
        } else {
            left.next()
        };
        out.extend(next);
    }
    out.extend(left);
    out.extend(right);
    Ok(out)
}

/// Sorts with the comparison of the routine. The standard library's sort may stop the process when a
/// comparison contradicts itself, so the merge is written here.
fn sort(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut runs: Vec<Vec<Value>> = items(i, "VL-SORT", &a[0])?
        .into_iter()
        .map(|item| vec![item])
        .collect();
    while runs.len() > 1 {
        let mut merged = Vec::with_capacity(runs.len().div_ceil(2));
        let mut pairs = runs.into_iter();
        while let Some(left) = pairs.next() {
            merged.push(match pairs.next() {
                Some(right) => merge(i, &a[1], left, right)?,
                None => left,
            });
        }
        runs = merged;
    }
    Ok(Value::list(runs.pop().unwrap_or_default().into_iter()))
}

fn remove(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut list = items(i, "VL-REMOVE", &a[1])?;
    list.retain(|item| !equal(item, &a[0], 0.0));
    Ok(Value::list(list.into_iter()))
}

/// The items for which the answer of the function is `keep`.
fn filter(i: &mut Interpreter<'_>, name: &str, a: &[Value], keep: bool) -> Result<Value> {
    let mut out = Vec::new();
    for item in items(i, name, &a[1])? {
        i.check()?;
        if i.apply(&a[0], vec![item.clone()])?.truthy() == keep {
            out.push(item);
        }
    }
    Ok(Value::list(out.into_iter()))
}

fn remove_if(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    filter(i, "VL-REMOVE-IF", a, false)
}

fn remove_if_not(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    filter(i, "VL-REMOVE-IF-NOT", a, true)
}

fn member_if(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "VL-MEMBER-IF", &a[1])?;
    let mut items = a[1].items();
    loop {
        let here = items.rest();
        let Some(item) = items.next() else {
            return Ok(Value::Nil);
        };
        i.check()?;
        if i.apply(&a[0], vec![item.clone()])?.truthy() {
            return Ok(here.clone());
        }
    }
}

fn position(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    check(i, "VL-POSITION", &a[1])?;
    let found = a[1].items().position(|item| equal(item, &a[0], 0.0));
    Ok(found
        .and_then(|index| i32::try_from(index).ok())
        .map_or(Value::Nil, Value::Int))
}

/// Calls the function with the items of the lists side by side until its answer is `stop`.
fn scan(i: &mut Interpreter<'_>, name: &str, a: &[Value], stop: bool) -> Result<Option<Value>> {
    let lists = a[1..]
        .iter()
        .map(|list| items(i, name, list))
        .collect::<Result<Vec<_>>>()?;
    for index in 0..lists.iter().map(Vec::len).min().unwrap_or(0) {
        i.check()?;
        let args = lists.iter().map(|list| list[index].clone()).collect();
        let answer = i.apply(&a[0], args)?;
        if answer.truthy() == stop {
            return Ok(Some(answer));
        }
    }
    Ok(None)
}

fn some(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(scan(i, "VL-SOME", a, true)?.unwrap_or(Value::Nil))
}

fn every(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let failed = scan(i, "VL-EVERY", a, false)?.is_some();
    Ok(i.truth(!failed))
}

fn text_to_list(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let Value::Text(text) = &a[0] else {
        return Err(i.wrong("VL-STRING->LIST", "a string", &a[0]));
    };
    let codes: Vec<Value> = text
        .as_str()
        .chars()
        .map(|c| Value::Int(u32::from(c).cast_signed()))
        .collect();
    Ok(Value::list(codes.into_iter()))
}

fn list_to_text(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut out = String::new();
    for item in items(i, "VL-LIST->STRING", &a[0])? {
        let code = whole(i, "VL-LIST->STRING", &item)?;
        let c = u32::try_from(code).ok().and_then(char::from_u32);
        out.push(c.ok_or_else(|| Error::new(VALUE, "VL-LIST->STRING: not a character code"))?);
    }
    Ok(Value::text(out))
}

/// The rows of the functions named by the letters between `C` and `R`.
macro_rules! paths {
    ($($name:literal),* $(,)?) => {
        &[$(builtin($name, 1, 1, |i, a| follow(i, $name, &a[0]))),*]
    };
}

/// `CAR`, `CDR` and their combinations of up to four steps.
pub(crate) static PATHS: &[Builtin] = paths![
    "CAR", "CDR", "CAAR", "CADR", "CDAR", "CDDR", "CAAAR", "CAADR", "CADAR", "CADDR", "CDAAR",
    "CDADR", "CDDAR", "CDDDR", "CAAAAR", "CAAADR", "CAADAR", "CAADDR", "CADAAR", "CADADR",
    "CADDAR", "CADDDR", "CDAAAR", "CDAADR", "CDADAR", "CDADDR", "CDDAAR", "CDDADR", "CDDDAR",
    "CDDDDR",
];

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("CONS", 2, 2, cons),
    builtin("LIST", 0, MANY, list),
    builtin("APPEND", 0, MANY, append),
    builtin("REVERSE", 1, 1, reverse),
    builtin("LENGTH", 1, 1, length),
    builtin("NTH", 2, 2, nth),
    builtin("LAST", 1, 1, last),
    builtin("MEMBER", 2, 2, member),
    builtin("ASSOC", 2, 2, assoc),
    builtin("SUBST", 3, 3, substitute),
    builtin("NULL", 1, 1, null),
    builtin("NOT", 1, 1, null),
    builtin("ATOM", 1, 1, atom),
    builtin("LISTP", 1, 1, list_p),
    builtin("VL-CONSP", 1, 1, pair_p),
    builtin("VL-LIST*", 1, MANY, list_star),
    builtin("VL-LIST-LENGTH", 1, 1, list_length),
    builtin("EQ", 2, 2, eq),
    builtin("EQUAL", 2, 3, equal_values),
    builtin("VL-SORT", 2, 2, sort),
    builtin("VL-REMOVE", 2, 2, remove),
    builtin("VL-REMOVE-IF", 2, 2, remove_if),
    builtin("VL-REMOVE-IF-NOT", 2, 2, remove_if_not),
    builtin("VL-MEMBER-IF", 2, 2, member_if),
    builtin("VL-POSITION", 2, 2, position),
    builtin("VL-SOME", 2, MANY, some),
    builtin("VL-EVERY", 2, MANY, every),
    builtin("VL-STRING->LIST", 1, 1, text_to_list),
    builtin("VL-LIST->STRING", 1, 1, list_to_text),
];

fn list_star(_: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(a.split_last().map_or(Value::Nil, |(tail, items)| {
        Value::list_with(items.iter().cloned(), tail.clone())
    }))
}
