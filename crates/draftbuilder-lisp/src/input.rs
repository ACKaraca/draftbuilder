//! The functions that ask the user: points, distances, angles, numbers, texts, keywords and objects.

use serde_json::{Value as Json, json};

use crate::error::{Error, Result, VALUE};
use crate::eval::{Builtin, Interpreter, builtin};
use crate::strings::text;
use crate::value::{Value, number};

/// The two plane coordinates of a point.
fn plane(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<[f64; 2]> {
    let mut numbers = value.items().map(number);
    match (numbers.next(), numbers.next()) {
        (Some(Some(x)), Some(Some(y))) => Ok([x, y]),
        _ => Err(i.wrong(function, "a point", value)),
    }
}

fn point(json: &Json) -> Value {
    let part = |index: usize| Value::Real(json[index].as_f64().unwrap_or(0.0));
    Value::list([part(0), part(1), Value::Real(0.0)].into_iter())
}

/// `initget`: the limits and the keywords of the next question.
fn restrict(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut restriction = (0, String::new());
    for value in a {
        match value {
            Value::Int(bits) => restriction.0 = *bits,
            Value::Text(words) => words.as_str().clone_into(&mut restriction.1),
            Value::Nil => {}
            other => return Err(i.wrong("INITGET", "an integer or a string", other)),
        }
    }
    i.restriction = Some(restriction);
    Ok(Value::Nil)
}

/// Asks for a value of `kind`. The point and the prompt may come in either order.
fn ask(i: &mut Interpreter<'_>, function: &str, kind: &str, a: &[Value]) -> Result<Value> {
    let (bits, keywords) = i.restriction.take().unwrap_or_default();
    let mut request = json!({"kind": kind, "prompt": "", "bits": bits, "keywords": keywords});
    for value in a {
        match value {
            Value::Text(prompt) => request["prompt"] = json!(prompt.as_str()),
            Value::Nil => {}
            other => request["base"] = json!(plane(i, function, other)?),
        }
    }
    let answer = i.host.input(&request)?;
    if let Some(text) = answer["text"].as_str() {
        return Ok(Value::text(text));
    }
    if let Some(number) = answer["number"].as_f64() {
        let whole = answer["number"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|_| kind == "integer");
        return Ok(whole.map_or(Value::Real(number), Value::Int));
    }
    if let Some(id) = answer["object"].as_str() {
        let found = [Value::Entity(id.into()), point(&answer["point"])];
        return Ok(Value::list(found.into_iter()));
    }
    Ok(match &answer["point"] {
        Json::Null => Value::Nil,
        found => point(found),
    })
}

fn get_point(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "GETPOINT", "point", a)
}

fn get_corner(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    plane(i, "GETCORNER", &a[0])?;
    ask(i, "GETCORNER", "corner", a)
}

fn get_distance(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "GETDIST", "distance", a)
}

fn get_angle(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "GETANGLE", "angle", a)
}

fn get_integer(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "GETINT", "integer", a)
}

fn get_real(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "GETREAL", "real", a)
}

fn get_keyword(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    if i.restriction.as_ref().is_none_or(|r| r.1.trim().is_empty()) {
        return Err(Error::new(VALUE, "GETKWORD: INITGET has given no keywords"));
    }
    ask(i, "GETKWORD", "keyword", a)
}

fn pick(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ask(i, "ENTSEL", "object", a)
}

/// `getstring`: a text, which holds spaces when the first of two arguments says so. `initget` does not
/// limit it.
fn get_string(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (spaces, prompt) = match a {
        [Value::Text(prompt)] => (false, prompt.as_str()),
        [spaces, rest @ ..] => {
            let prompt = rest.first().map(|p| text(i, "GETSTRING", p)).transpose()?;
            (spaces.truthy(), prompt.unwrap_or_default())
        }
        [] => (false, ""),
    };
    let request =
        json!({"kind": "string", "prompt": prompt, "bits": 0, "keywords": "", "spaces": spaces});
    let answer = i.host.input(&request)?;
    Ok(Value::text(answer["text"].as_str().unwrap_or_default()))
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("INITGET", 0, 2, restrict),
    builtin("GETPOINT", 0, 2, get_point),
    builtin("GETCORNER", 1, 2, get_corner),
    builtin("GETDIST", 0, 2, get_distance),
    builtin("GETANGLE", 0, 2, get_angle),
    builtin("GETORIENT", 0, 2, get_angle),
    builtin("GETINT", 0, 1, get_integer),
    builtin("GETREAL", 0, 1, get_real),
    builtin("GETSTRING", 0, 2, get_string),
    builtin("GETKWORD", 0, 1, get_keyword),
    builtin("ENTSEL", 0, 1, pick),
];
