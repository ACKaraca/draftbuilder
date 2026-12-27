//! The functions that reach the drawing: commands and settings.

use serde_json::Value as Json;

use crate::error::Result;
use crate::eval::{Builtin, Interpreter, MANY, builtin};
use crate::strings::text;
use crate::value::{Value, number};

/// A number as the command line reads it.
fn spell_number(value: &Value) -> Option<String> {
    match value {
        Value::Int(n) => Some(n.to_string()),
        Value::Real(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A list of two or three numbers as a typed point. A height of zero is left out, because most
/// prompts ask for a point in the plane.
fn spell_point(value: &Value) -> Option<String> {
    let mut items = value.items();
    let mut parts: Vec<&Value> = items.by_ref().take(4).collect();
    if !(2..=3).contains(&parts.len()) || items.rest().truthy() {
        return None;
    }
    if parts.len() == 3 && parts.last().and_then(|z| number(z)) == Some(0.0) {
        parts.pop();
    }
    let spelled: Option<Vec<String>> = parts.into_iter().map(spell_number).collect();
    spelled.map(|parts| parts.join(","))
}

/// An argument of `COMMAND` as typed text.
fn spell(i: &Interpreter<'_>, value: &Value) -> Result<String> {
    let found = match value {
        Value::Text(text) => Some(text.as_str().to_owned()),
        Value::Entity(id) => Some(id.to_string()),
        Value::Set(objects) => Some(objects.borrow().items().join(" ")),
        Value::Pair(pair) => match &pair.car {
            // An object with the point it was picked at: the point says which part is meant.
            Value::Entity(_) => value.items().nth(1).and_then(spell_point),
            _ => spell_point(value),
        },
        other => spell_number(other),
    };
    found.ok_or_else(|| {
        i.wrong(
            "COMMAND",
            "a string, a number, a point, an object or a selection set",
            value,
        )
    })
}

fn command(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    if a.is_empty() {
        i.host.cancel()?;
        return Ok(Value::Nil);
    }
    for argument in a {
        i.check()?;
        if !argument.truthy() {
            i.host.cancel()?;
            continue;
        }
        let typed = spell(i, argument)?;
        if typed == "\\" {
            i.host.pause()?;
            continue;
        }
        i.host.command(&typed)?;
    }
    Ok(Value::Nil)
}

fn checked_command(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    command(i, a)?;
    Ok(i.truth(true))
}

/// A setting as a value of the language: a flag is 1 or 0, a point is a list.
pub(crate) fn value_of(json: &Json) -> Value {
    match json {
        Json::Bool(yes) => Value::Int(i32::from(*yes)),
        Json::Number(n) => n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .map_or_else(|| Value::Real(n.as_f64().unwrap_or(0.0)), Value::Int),
        Json::String(text) => Value::text(text.as_str()),
        Json::Array(items) => Value::list(items.iter().map(value_of)),
        Json::Null | Json::Object(_) => Value::Nil,
    }
}

/// The value of the setting `name`; nil, or what the routine set, when DraftBuilder has no such
/// setting.
pub(crate) fn setting(i: &mut Interpreter<'_>, name: &str) -> Result<Value> {
    if let Some(json) = i.host.setting(name)? {
        return Ok(value_of(&json));
    }
    unknown(i, name)?;
    Ok(i.unknown_settings
        .get(&name.to_uppercase())
        .cloned()
        .unwrap_or(Value::Nil))
}

/// Says once per run that the setting `name` has no effect.
fn unknown(i: &mut Interpreter<'_>, name: &str) -> Result<()> {
    let name = name.to_uppercase();
    if !i.unknown_settings.contains_key(&name) {
        i.host
            .print(&format!("\nDraftBuilder has no setting {name}.\n"))?;
        i.unknown_settings.insert(name, Value::Nil);
    }
    Ok(())
}

fn get_setting(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let name = text(i, "GETVAR", &a[0])?;
    setting(i, name)
}

fn set_setting(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let name = text(i, "SETVAR", &a[0])?;
    let value = &a[1];
    // Nil is what a setting without an effect had, so putting it back is no fault.
    let known = match value {
        Value::Nil if i.unknown_settings.contains_key(&name.to_uppercase()) => false,
        _ => {
            let spelled = match value {
                Value::Text(text) => Some(text.as_str().to_owned()),
                Value::Pair(_) => spell_point(value),
                other => spell_number(other),
            };
            let spelled =
                spelled.ok_or_else(|| i.wrong("SETVAR", "a string, a number or a point", value))?;
            i.host.set_setting(name, &spelled)?
        }
    };
    if !known {
        unknown(i, name)?;
        i.unknown_settings
            .insert(name.to_uppercase(), value.clone());
    }
    Ok(value.clone())
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("COMMAND", 0, MANY, command),
    builtin("COMMAND-S", 0, MANY, command),
    builtin("VL-CMDF", 0, MANY, checked_command),
    builtin("GETVAR", 1, 1, get_setting),
    builtin("SETVAR", 2, 2, set_setting),
];
