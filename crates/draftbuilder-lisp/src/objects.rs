//! The functions for the objects of the drawing as lists of group codes, selection sets and tables.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Value as Json, json};

use crate::drawing::value_of;
use crate::error::{Error, Result, VALUE};
use crate::eval::{Builtin, Interpreter, builtin};
use crate::strings::{text, wildcard};
use crate::value::{Objects, Value, number};

/// The code of the object itself, of the first object of a block, of the extended data and of the
/// tests of a filter.
const SELF: i32 = -1;
const FIRST: i32 = -2;
const EXTENDED: i32 = -3;
const TEST: i32 = -4;
/// The code of the name that starts the extended data of an application.
const APPLICATION: i32 = 1001;

/// What goes on from one call to the next.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The records of an object that `entmake` gets one at a time.
    records: Vec<Json>,
    /// How far `tblnext` is in each table.
    tables: BTreeMap<String, usize>,
}

fn entity<'v>(i: &Interpreter<'_>, function: &str, value: &'v Value) -> Result<&'v Rc<str>> {
    match value {
        Value::Entity(id) => Ok(id),
        other => Err(i.wrong(function, "an object", other)),
    }
}

fn set<'v>(
    i: &Interpreter<'_>,
    function: &str,
    value: &'v Value,
) -> Result<&'v Rc<RefCell<Objects>>> {
    match value {
        Value::Set(objects) => Ok(objects),
        other => Err(i.wrong(function, "a selection set", other)),
    }
}

/// The object a request answers with; nil for none.
fn found(json: &Json) -> Value {
    json.as_str()
        .map_or(Value::Nil, |id| Value::Entity(id.into()))
}

/// The selection set of the objects a request answers with; nil for none.
fn found_all(json: &Json) -> Value {
    let mut objects = Objects::default();
    for id in json.as_array().into_iter().flatten() {
        if let Some(id) = id.as_str() {
            objects.add(id.into());
        }
    }
    if objects.items().is_empty() {
        return Value::Nil;
    }
    Value::Set(Rc::new(RefCell::new(objects)))
}

/// The groups of a record as pairs, with the extended data of the applications that match `wanted` in one
/// list of its own.
fn groups_of(record: &Json, wanted: &[&str]) -> Vec<Value> {
    let kind = record[0].as_str().unwrap_or_default();
    let mut out = vec![Value::pair(Value::Int(0), Value::text(kind))];
    let mut applications: Vec<Vec<Value>> = Vec::new();
    for group in record[1].as_array().into_iter().flatten() {
        let code = group[0].as_i64().and_then(|c| i32::try_from(c).ok());
        let code = code.unwrap_or_default();
        let value = match code {
            FIRST => found(&group[1]),
            _ => value_of(&group[1]),
        };
        if code == APPLICATION {
            applications.push(vec![value]);
        } else if let Some(data) = applications.last_mut().filter(|_| code >= 1000) {
            data.push(Value::pair(Value::Int(code), value));
        } else {
            out.push(Value::pair(Value::Int(code), value));
        }
    }
    applications.retain(|data| {
        let name = match data.first() {
            Some(Value::Text(name)) => name.as_str().to_lowercase(),
            _ => String::new(),
        };
        wanted.iter().any(|w| wildcard(&name, &w.to_lowercase()))
    });
    if !applications.is_empty() {
        let lists = applications
            .into_iter()
            .map(|data| Value::list(data.into_iter()));
        out.push(Value::pair(Value::Int(EXTENDED), Value::list(lists)));
    }
    out
}

fn get(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let id = entity(i, "ENTGET", &a[0])?;
    let mut wanted = Vec::new();
    for name in a.get(1).into_iter().flat_map(Value::items) {
        wanted.push(text(i, "ENTGET", name)?);
    }
    let request = json!({"object": **id, "extended": !wanted.is_empty()});
    let record = i.host.request("object.read", &request)?;
    if record.is_null() {
        return Ok(Value::Nil);
    }
    let own = Value::pair(Value::Int(SELF), a[0].clone());
    let groups = groups_of(&record, &wanted);
    Ok(Value::list(std::iter::once(own).chain(groups)))
}

/// The value of a group as it is sent.
fn json_of(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<Json> {
    match value {
        Value::Int(n) => Ok(json!(n)),
        Value::Real(n) => Ok(json!(n)),
        Value::Text(text) => Ok(json!(text.as_str())),
        Value::Entity(id) => Ok(json!(**id)),
        Value::Pair(_) => {
            let numbers: Option<Vec<f64>> = value.items().map(number).collect();
            let numbers = numbers.map(|n| json!(n));
            numbers.ok_or_else(|| i.wrong(function, "a point", value))
        }
        other => Err(i.wrong(function, "a value of a group", other)),
    }
}

/// The code and the value of a group.
fn group<'v>(i: &Interpreter<'_>, function: &str, value: &'v Value) -> Result<(i32, &'v Value)> {
    match value {
        Value::Pair(pair) => match pair.car {
            Value::Int(code) => Ok((code, &pair.cdr)),
            _ => Err(i.wrong(function, "a group code with its value", value)),
        },
        _ => Err(i.wrong(function, "a group code with its value", value)),
    }
}

/// The record that a list of groups describes, and the object it names.
fn record_of(i: &Interpreter<'_>, function: &str, list: &Value) -> Result<(Json, Option<Rc<str>>)> {
    let (mut kind, mut own) = (Json::Null, None);
    let (mut groups, mut extended) = (Vec::new(), Vec::new());
    for item in list.items() {
        let (code, value) = group(i, function, item)?;
        match code {
            0 => kind = json!(text(i, function, value)?),
            SELF => own = Some(Rc::clone(entity(i, function, value)?)),
            FIRST => {}
            EXTENDED => {
                for data in value.items() {
                    let mut parts = data.items();
                    let name = parts.next().unwrap_or(&Value::Nil);
                    extended.push(json!([APPLICATION, text(i, function, name)?]));
                    for part in parts {
                        let (code, value) = group(i, function, part)?;
                        extended.push(json!([code, json_of(i, function, value)?]));
                    }
                }
            }
            _ => groups.push(json!([code, json_of(i, function, value)?])),
        }
    }
    groups.append(&mut extended);
    Ok((json!([kind, groups]), own))
}

fn modify(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (mut record, own) = record_of(i, "ENTMOD", &a[0])?;
    let own = own.ok_or_else(|| Error::new(VALUE, "ENTMOD: the list names no object"))?;
    if record[0].is_null() {
        let old = json!({"object": *own, "extended": false});
        record[0] = i.host.request("object.read", &old)?[0].take();
        if record[0].is_null() {
            return Ok(Value::Nil);
        }
    }
    let request = json!({"object": *own, "record": record});
    let changed = i.host.request("object.write", &request)?;
    Ok(if changed == true {
        a[0].clone()
    } else {
        Value::Nil
    })
}

/// Makes the object that `list` describes; `None` while its vertices or attributes are missing.
fn make(i: &mut Interpreter<'_>, function: &str, list: &Value) -> Result<Option<Value>> {
    let (record, _) = record_of(i, function, list)?;
    let kind = record[0].as_str().unwrap_or_default().to_uppercase();
    if kind.is_empty() {
        return Err(Error::new(
            VALUE,
            format!("{function}: the list has no group 0"),
        ));
    }
    let mut groups = record[1].as_array().into_iter().flatten();
    let opens = match kind.as_str() {
        "POLYLINE" => true,
        "INSERT" => groups.any(|g| g[0] == 66 && g[1] == 1),
        _ => false,
    };
    let goes_on = matches!(kind.as_str(), "VERTEX" | "ATTRIB") && !i.objects.records.is_empty();
    if !goes_on && kind != "SEQEND" {
        // Another object ends one that was not finished: it is not made.
        i.objects.records.clear();
    }
    i.objects.records.push(record);
    if opens || goes_on {
        return Ok(None);
    }
    let records = std::mem::take(&mut i.objects.records);
    let made = i
        .host
        .request("object.make", &json!({"records": records}))?;
    Ok(Some(found(&made)))
}

fn make_list(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    make(i, "ENTMAKE", &a[0])?;
    Ok(a[0].clone())
}

fn make_object(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(make(i, "ENTMAKEX", &a[0])?.unwrap_or(Value::Nil))
}

fn erase(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let request = json!({"object": **entity(i, "ENTDEL", &a[0])?});
    let erased = i.host.request("object.erase", &request)?;
    Ok(if erased == true {
        a[0].clone()
    } else {
        Value::Nil
    })
}

fn last(i: &mut Interpreter<'_>, _: &[Value]) -> Result<Value> {
    Ok(found(&i.host.request("object.last", &json!({}))?))
}

fn next(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let request = match a.first() {
        Some(after) => json!({"object": **entity(i, "ENTNEXT", after)?}),
        None => json!({}),
    };
    Ok(found(&i.host.request("object.next", &request)?))
}

fn by_handle(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let request = json!({"handle": text(i, "HANDENT", &a[0])?});
    Ok(found(&i.host.request("object.find", &request)?))
}

/// The groups of a filter as they are sent.
fn filter_of(i: &Interpreter<'_>, list: &Value) -> Result<Json> {
    const NAME: &str = "SSGET";
    let mut groups = Vec::new();
    for item in list.items() {
        let (code, value) = group(i, NAME, item)?;
        let value = match code {
            EXTENDED => {
                let mut names = Vec::new();
                for data in value.items() {
                    let name = data.items().next().unwrap_or(data);
                    names.push(json!(text(i, NAME, name)?));
                }
                Json::Array(names)
            }
            TEST => json!(text(i, NAME, value)?),
            _ => json_of(i, NAME, value)?,
        };
        groups.push(json!([code, value]));
    }
    Ok(Json::Array(groups))
}

fn is_point(value: &Value) -> bool {
    let mut items = value.items();
    matches!(items.next(), Some(first) if number(first).is_some())
}

/// `ssget`: the objects of a method, of the user when no method is given, that pass the filter.
fn select(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    const NAME: &str = "SSGET";
    let plane = |i: &Interpreter<'_>, value: &Value| {
        let point: Option<Vec<f64>> = value.items().take(2).map(number).collect();
        let point = point.filter(|p| p.len() == 2);
        point.ok_or_else(|| i.wrong(NAME, "a point", value))
    };
    let (word, mut rest) = match a {
        [Value::Text(word), rest @ ..] => (word.as_str().to_uppercase(), rest),
        rest => (String::new(), rest),
    };
    let word = word.trim_start_matches('_');
    let (method, wanted) = match word {
        "X" => ("everything", 0),
        "A" => ("all", 0),
        "L" => ("last", 0),
        "P" => ("previous", 0),
        "I" => ("current", 0),
        "W" => ("window", 2),
        "C" => ("crossing", 2),
        "WP" => ("window_polygon", 1),
        "CP" => ("crossing_polygon", 1),
        "F" => ("fence", 1),
        "" if rest.first().is_some_and(is_point) => ("point", 1),
        // The letters after a colon say how the user picks. The window has its own ways for that.
        _ if word.is_empty() || word.starts_with(':') => ("objects", 0),
        _ => {
            let text = format!("{NAME}: there is no method {word}");
            return Err(Error::new(VALUE, text));
        }
    };
    let mut request = json!({"method": method});
    if wanted > 0 {
        let Some((points, others)) = rest.split_at_checked(wanted) else {
            return Err(Error::new(
                VALUE,
                format!("{NAME}: {word} needs its points"),
            ));
        };
        rest = others;
        let points: Vec<&Value> = match points {
            [list] if method != "point" => list.items().collect(),
            points => points.iter().collect(),
        };
        let points = points.into_iter().map(|p| plane(i, p));
        request["points"] = json!(points.collect::<Result<Vec<_>>>()?);
    }
    if let Some(filter) = rest.iter().find(|value| value.truthy()) {
        request["filter"] = filter_of(i, filter)?;
    }
    if method == "objects" {
        let question = json!({"kind": "objects", "prompt": "", "bits": 0, "keywords": ""});
        let mut picked = i.host.input(&question)?;
        if picked["objects"].is_null() {
            return Ok(Value::Nil);
        }
        request["objects"] = picked["objects"].take();
    }
    Ok(found_all(&i.host.request("object.select", &request)?))
}

fn length(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let length = set(i, "SSLENGTH", &a[0])?.borrow().items().len();
    Ok(Value::Int(i32::try_from(length).unwrap_or(i32::MAX)))
}

fn name(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let objects = set(i, "SSNAME", &a[0])?.borrow();
    let at = number(&a[1]).ok_or_else(|| i.wrong("SSNAME", "a number", &a[1]))?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a number that is not negative; one that is too large is past the end"
    )]
    let item = (at >= 0.0).then(|| objects.items().get(at as usize));
    Ok(item
        .flatten()
        .map_or(Value::Nil, |id| Value::Entity(Rc::clone(id))))
}

fn add(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let to = match a.get(1) {
        Some(to) => Rc::clone(set(i, "SSADD", to)?),
        None => Rc::default(),
    };
    match a.first() {
        Some(Value::Set(from)) if !Rc::ptr_eq(from, &to) => {
            for id in from.borrow().items() {
                to.borrow_mut().add(Rc::clone(id));
            }
        }
        Some(Value::Set(_)) | None => {}
        Some(object) => to.borrow_mut().add(Rc::clone(entity(i, "SSADD", object)?)),
    }
    Ok(Value::Set(to))
}

fn remove(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let id = entity(i, "SSDEL", &a[0])?;
    let removed = set(i, "SSDEL", &a[1])?.borrow_mut().remove(id);
    Ok(if removed { a[1].clone() } else { Value::Nil })
}

fn member(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let id = entity(i, "SSMEMB", &a[0])?;
    let found = set(i, "SSMEMB", &a[1])?.borrow().contains(id);
    Ok(if found { a[0].clone() } else { Value::Nil })
}

fn definition(i: &mut Interpreter<'_>, table: &str, name: &str) -> Result<Value> {
    let request = json!({"table": table, "name": name});
    let record = i.host.request("table.read", &request)?;
    Ok(if record.is_null() {
        Value::Nil
    } else {
        Value::list(groups_of(&record, &[]).into_iter())
    })
}

fn search(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (table, name) = (text(i, "TBLSEARCH", &a[0])?, text(i, "TBLSEARCH", &a[1])?);
    definition(i, table, name)
}

fn next_definition(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let table = text(i, "TBLNEXT", &a[0])?.to_uppercase();
    let names = i.host.request("table.names", &json!({"table": table}))?;
    let at = i.objects.tables.entry(table.clone()).or_default();
    if a.get(1).is_some_and(Value::truthy) {
        *at = 0;
    }
    let Some(name) = names[*at].as_str() else {
        return Ok(Value::Nil);
    };
    *at += 1;
    definition(i, &table, name)
}

/// `regapp`: extended data needs no registration here, so every name is accepted.
fn register(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    text(i, "REGAPP", &a[0])?;
    Ok(a[0].clone())
}

/// `entupd`: an object is drawn again when it changes.
fn update(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    entity(i, "ENTUPD", &a[0])?;
    Ok(a[0].clone())
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("ENTGET", 1, 2, get),
    builtin("ENTMOD", 1, 1, modify),
    builtin("ENTMAKE", 1, 1, make_list),
    builtin("ENTMAKEX", 1, 1, make_object),
    builtin("ENTDEL", 1, 1, erase),
    builtin("ENTLAST", 0, 0, last),
    builtin("ENTNEXT", 0, 1, next),
    builtin("ENTUPD", 1, 1, update),
    builtin("HANDENT", 1, 1, by_handle),
    builtin("REGAPP", 1, 1, register),
    builtin("SSGET", 0, 4, select),
    builtin("SSLENGTH", 1, 1, length),
    builtin("SSNAME", 2, 2, name),
    builtin("SSADD", 0, 2, add),
    builtin("SSDEL", 2, 2, remove),
    builtin("SSMEMB", 2, 2, member),
    builtin("TBLSEARCH", 2, 3, search),
    builtin("TBLNEXT", 1, 2, next_definition),
];
