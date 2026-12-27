//! Text files: reading, writing, finding and choosing them, and the parts of their names. The
//! application reads and writes them; a routine holds the text of a file it reads.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value as Json, json};

use crate::error::{Error, Result, VALUE};
use crate::eval::{Builtin, Interpreter, builtin};
use crate::strings::text;
use crate::value::{File, Value};

/// The bit of `getfiled` that asks for a file to write.
const NEW_FILE: i32 = 1;

fn file<'v>(i: &Interpreter<'_>, function: &str, value: &'v Value) -> Result<&'v RefCell<File>> {
    match value {
        Value::File(file) => Ok(file),
        other => Err(i.wrong(function, "a file", other)),
    }
}

fn closed(function: &str) -> Error {
    Error::new(VALUE, format!("{function}: the file is closed"))
}

/// The text of `answer`, or nil.
fn text_or_nil(answer: &Json) -> Value {
    answer.as_str().map_or(Value::Nil, Value::text)
}

/// `open`: nil when there is no such file, or no such folder to write it in.
fn open(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let path = text(i, "OPEN", &a[0])?;
    let mode = text(i, "OPEN", &a[1])?.to_lowercase();
    let encoding = match a.get(2) {
        Some(encoding) => text(i, "OPEN", encoding)?.to_lowercase(),
        None => String::new(),
    };
    let file = match mode.as_str() {
        "r" => {
            let answer = i.host.request("file.read", &json!({"path": path}))?;
            match text_or_nil(&answer) {
                Value::Text(text) => File::Read { text, at: 0 },
                _ => return Ok(Value::Nil),
            }
        }
        "w" | "a" => {
            let request =
                json!({"path": path, "append": mode == "a", "mark": encoding == "utf8-bom"});
            let answer = i.host.request("file.open", &request)?;
            match answer.as_u64() {
                Some(number) => File::Write(number),
                None => return Ok(Value::Nil),
            }
        }
        _ => {
            return Err(Error::new(VALUE, "OPEN: the mode is \"r\", \"w\" or \"a\""));
        }
    };
    Ok(Value::File(Rc::new(RefCell::new(file))))
}

fn close(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let before = file(i, "CLOSE", &a[0])?.replace(File::Closed);
    match before {
        File::Write(number) => {
            i.host.request("file.close", &json!({"file": number}))?;
        }
        File::Read { .. } => {}
        File::Closed => return Err(closed("CLOSE")),
    }
    Ok(Value::Nil)
}

/// Takes the next part of a file that is read: `take` gives its value and its length in bytes. Nil at the
/// end.
fn next(
    i: &Interpreter<'_>,
    function: &str,
    a: &Value,
    take: fn(&str) -> (Value, usize),
) -> Result<Value> {
    match &mut *file(i, function, a)?.borrow_mut() {
        File::Read { text, at } => {
            let rest = text.as_str().get(*at..).unwrap_or_default();
            if rest.is_empty() {
                return Ok(Value::Nil);
            }
            let (value, length) = take(rest);
            *at += length;
            Ok(value)
        }
        File::Write(_) => Err(Error::new(
            VALUE,
            format!("{function}: the file is open for writing"),
        )),
        File::Closed => Err(closed(function)),
    }
}

fn read_line(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    next(i, "READ-LINE", &a[0], |rest| {
        let line = rest.split_inclusive('\n').next().unwrap_or(rest);
        let shown = line.strip_suffix('\n').unwrap_or(line);
        let shown = shown.strip_suffix('\r').unwrap_or(shown);
        (Value::text(shown), line.len())
    })
}

/// `read-char`: the code of the next character. The end of a line is one character, 10.
fn read_character(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    next(i, "READ-CHAR", &a[0], |rest| {
        if rest.starts_with("\r\n") {
            return (Value::Int(10), 2);
        }
        rest.chars().next().map_or((Value::Nil, 0), |c| {
            let code = i32::try_from(u32::from(c)).unwrap_or_default();
            (Value::Int(code), c.len_utf8())
        })
    })
}

/// Writes `text` to the file `to`, or to the command line when there is none.
pub(crate) fn write(
    i: &mut Interpreter<'_>,
    function: &str,
    text: &str,
    to: Option<&Value>,
) -> Result<()> {
    let Some(to) = to.filter(|to| to.truthy()) else {
        return i.host.print(text);
    };
    let number = match &*file(i, function, to)?.borrow() {
        File::Write(number) => *number,
        File::Read { .. } => {
            return Err(Error::new(
                VALUE,
                format!("{function}: the file is open for reading"),
            ));
        }
        File::Closed => return Err(closed(function)),
    };
    i.host
        .request("file.write", &json!({"file": number, "text": text}))
        .map(|_| ())
}

fn write_line(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let line = format!("{}\n", text(i, "WRITE-LINE", &a[0])?);
    write(i, "WRITE-LINE", &line, a.get(1))?;
    Ok(a[0].clone())
}

fn write_character(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let character = match &a[0] {
        Value::Int(code) => u32::try_from(*code).ok().and_then(char::from_u32),
        _ => None,
    };
    let Some(character) = character.filter(|c| *c != '\0') else {
        return Err(i.wrong("WRITE-CHAR", "the code of a character", &a[0]));
    };
    write(i, "WRITE-CHAR", &character.to_string(), a.get(1))?;
    Ok(a[0].clone())
}

fn find(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let path = text(i, "FINDFILE", &a[0])?;
    let answer = i.host.request("file.find", &json!({"path": path}))?;
    Ok(text_or_nil(&answer))
}

/// `getfiled`: lets the user choose a file; nil when they choose none.
fn choose(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let title = text(i, "GETFILED", &a[0])?;
    text(i, "GETFILED", &a[1])?;
    let endings = text(i, "GETFILED", &a[2])?;
    let Value::Int(flags) = a[3] else {
        return Err(i.wrong("GETFILED", "a whole number", &a[3]));
    };
    let new = flags & NEW_FILE != 0;
    let kind = if new { "new_file" } else { "file" };
    let request = json!({"kind": kind, "prompt": title, "bits": 0, "keywords": ""});
    let answer = i.host.input(&request)?;
    let Some(path) = answer["text"].as_str() else {
        return Ok(Value::Nil);
    };
    let ending = endings.split(';').next().unwrap_or_default().trim();
    if new && !ending.is_empty() && ending != "*" && split(path).2.is_none() {
        return Ok(Value::text(format!("{path}.{ending}")));
    }
    Ok(Value::text(path))
}

/// The folder, the name without its ending, and the ending with its dot of `path`.
fn split(path: &str) -> (Option<&str>, &str, Option<&str>) {
    let (folder, name) = match path.rfind(['/', '\\']) {
        Some(at) => (Some(&path[..at]), &path[at + 1..]),
        None => (None, path),
    };
    match name.rfind('.') {
        Some(at) => (folder, &name[..at], Some(&name[at..])),
        None => (folder, name, None),
    }
}

fn folder_of(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (folder, ..) = split(text(i, "VL-FILENAME-DIRECTORY", &a[0])?);
    Ok(Value::text(folder.unwrap_or_default()))
}

fn base_of(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (_, base, _) = split(text(i, "VL-FILENAME-BASE", &a[0])?);
    Ok(Value::text(base))
}

fn ending_of(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (.., ending) = split(text(i, "VL-FILENAME-EXTENSION", &a[0])?);
    Ok(ending.map_or(Value::Nil, Value::text))
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("OPEN", 2, 3, open),
    builtin("CLOSE", 1, 1, close),
    builtin("READ-LINE", 1, 1, read_line),
    builtin("READ-CHAR", 1, 1, read_character),
    builtin("WRITE-LINE", 1, 2, write_line),
    builtin("WRITE-CHAR", 1, 2, write_character),
    builtin("FINDFILE", 1, 1, find),
    builtin("GETFILED", 4, 4, choose),
    builtin("VL-FILENAME-DIRECTORY", 1, 1, folder_of),
    builtin("VL-FILENAME-BASE", 1, 1, base_of),
    builtin("VL-FILENAME-EXTENSION", 1, 1, ending_of),
];
