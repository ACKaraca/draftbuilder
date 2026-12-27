//! The filter of a selection: groups that an object must have, with the tests that a group -4 names.

use arc_base::{Error, Result};
use draftbuilder_lisp::wildcard;
use serde_json::{Value, json};

use crate::error::codes;

/// The deepest nesting of a filter.
const MAX_DEPTH: usize = 64;

enum Test {
    /// The object has a group of this code whose value passes. Each operator is for one coordinate.
    Group(Vec<String>, i16, Value),
    All(Vec<Test>),
    Any(Vec<Test>),
    /// Exactly one of them.
    One(Vec<Test>),
    None(Vec<Test>),
}

/// A filter that was read.
pub(super) struct Filter {
    test: Test,
    /// Whether it asks for extended data.
    pub(super) extended: bool,
}

fn invalid() -> Error {
    Error::new(codes::SELECTION_INVALID).with_detail("reason", "filter")
}

impl Filter {
    /// # Errors
    ///
    /// `db.cmd.selection_invalid` for groups that are not closed or an operator that does not exist.
    pub(super) fn of(groups: Vec<(i16, Value)>) -> Result<Self> {
        let extended = groups.iter().any(|(code, _)| *code == -3);
        let mut open: Vec<(String, Vec<Test>)> = vec![(String::new(), Vec::new())];
        let mut operators: Option<Vec<String>> = None;
        for (code, value) in groups {
            if code != -4 {
                let test = Test::Group(operators.take().unwrap_or_default(), code, value);
                open.last_mut().ok_or_else(invalid)?.1.push(test);
                continue;
            }
            let word = value.as_str().ok_or_else(invalid)?.trim().to_uppercase();
            if let Some(name) = word
                .strip_prefix('<')
                .filter(|name| ["AND", "OR", "XOR", "NOT"].contains(name))
            {
                if open.len() > MAX_DEPTH {
                    return Err(invalid());
                }
                open.push((name.to_owned(), Vec::new()));
            } else if let Some(name) = word
                .strip_suffix('>')
                .filter(|name| !name.is_empty() && name.chars().all(char::is_alphabetic))
            {
                let (opened, tests) = open.pop().ok_or_else(invalid)?;
                let test = match name {
                    _ if name != opened => return Err(invalid()),
                    "AND" => Test::All(tests),
                    "OR" => Test::Any(tests),
                    "XOR" => Test::One(tests),
                    "NOT" => Test::None(tests),
                    _ => return Err(invalid()),
                };
                open.last_mut().ok_or_else(invalid)?.1.push(test);
            } else {
                let list: Vec<String> = word.split(',').map(|o| o.trim().to_owned()).collect();
                let known = ["*", "=", "!=", "/=", "<>", "<", "<=", ">", ">=", "&", "&="];
                if !list.iter().all(|o| known.contains(&o.as_str())) {
                    return Err(invalid());
                }
                operators = Some(list);
            }
        }
        match (open.pop(), open.is_empty(), operators) {
            (Some((_, tests)), true, None) => Ok(Self {
                test: Test::All(tests),
                extended,
            }),
            _ => Err(invalid()),
        }
    }

    /// Whether the object with these groups passes.
    pub(super) fn holds(&self, groups: &[(i16, Value)]) -> bool {
        self.test.holds(groups)
    }
}

/// The value that a missing group stands for.
fn standard(code: i16) -> Option<Value> {
    Some(match code {
        6 => json!("ByLayer"),
        39 => json!(0.0),
        48 => json!(1.0),
        60 | 67 => json!(0),
        62 => json!(256),
        370 => json!(-1),
        _ => return None,
    })
}

impl Test {
    fn holds(&self, groups: &[(i16, Value)]) -> bool {
        match self {
            Self::All(tests) => tests.iter().all(|t| t.holds(groups)),
            Self::Any(tests) => tests.iter().any(|t| t.holds(groups)),
            Self::One(tests) => tests.iter().filter(|t| t.holds(groups)).count() == 1,
            Self::None(tests) => !tests.iter().any(|t| t.holds(groups)),
            Self::Group(_, -3, applications) => {
                let mut wanted = applications.as_array().into_iter().flatten();
                wanted.all(|name| {
                    groups
                        .iter()
                        .any(|(code, own)| *code == 1001 && matches(own, name))
                })
            }
            Self::Group(operators, code, value) => {
                let mut own = groups.iter().filter(|(c, _)| c == code).peekable();
                if own.peek().is_none() {
                    return standard(*code).is_some_and(|own| passes(operators, &own, value));
                }
                own.any(|(_, own)| passes(operators, own, value))
            }
        }
    }
}

fn matches(own: &Value, pattern: &Value) -> bool {
    match (own.as_str(), pattern.as_str()) {
        (Some(own), Some(pattern)) => wildcard(&own.to_lowercase(), &pattern.to_lowercase()),
        _ => false,
    }
}

fn passes(operators: &[String], own: &Value, wanted: &Value) -> bool {
    let first = operators.first().map_or("=", String::as_str);
    if let (Value::Array(own), Value::Array(wanted)) = (own, wanted) {
        // One operator is for all coordinates; a coordinate that is not named passes.
        let operator = |at: usize| match operators.len() {
            0 | 1 => first,
            _ => operators.get(at).map_or("*", String::as_str),
        };
        return own
            .iter()
            .zip(wanted)
            .enumerate()
            .all(|(at, (own, wanted))| compare(operator(at), own, wanted));
    }
    if own.is_string() {
        let same = matches(own, wanted);
        return match first {
            "*" => true,
            "=" => same,
            "!=" | "/=" | "<>" => !same,
            _ => false,
        };
    }
    compare(first, own, wanted)
}

fn compare(operator: &str, own: &Value, wanted: &Value) -> bool {
    if let "&" | "&=" = operator {
        let (Some(own), Some(mask)) = (own.as_i64(), wanted.as_i64()) else {
            return false;
        };
        return if operator == "&" {
            own & mask != 0
        } else {
            own & mask == mask
        };
    }
    let (Some(own), Some(wanted)) = (own.as_f64(), wanted.as_f64()) else {
        return operator == "*";
    };
    let same = (own - wanted).abs() <= 1e-9 * own.abs().max(1.0);
    match operator {
        "*" => true,
        "=" => same,
        "<" => own < wanted && !same,
        "<=" => own < wanted || same,
        ">" => own > wanted && !same,
        ">=" => own > wanted || same,
        _ => !same,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test code")]

    use super::*;

    fn holds(filter: Value, groups: &Value) -> bool {
        let filter = Filter::of(serde_json::from_value(filter).unwrap()).unwrap();
        filter.holds(&serde_json::from_value::<Vec<(i16, Value)>>(groups.clone()).unwrap())
    }

    #[test]
    fn a_filter_tests_the_groups_of_an_object() {
        let line = json!([
            [0, "LINE"],
            [8, "Walls"],
            [10, [1.0, 5.0, 0.0]],
            [70, 5],
            [40, 2.5]
        ]);
        for (filter, passes) in [
            (json!([[0, "line,ARC"], [8, "W*"]]), true),
            (json!([[0, "~LINE"]]), false),
            (json!([[62, 256], [6, "BYLAYER"]]), true),
            (json!([[62, 1]]), false),
            (json!([[-4, ">="], [40, 2.5], [-4, "<"], [40, 3]]), true),
            (json!([[-4, ">,<,*"], [10, [0.0, 6.0, 9.0]]]), true),
            (json!([[-4, "<,<,*"], [10, [0.0, 6.0, 9.0]]]), false),
            (json!([[-4, "&"], [70, 4]]), true),
            (json!([[-4, "&="], [70, 6]]), false),
            (
                json!([
                    [-4, "<OR"],
                    [0, "ARC"],
                    [-4, "<NOT"],
                    [8, "Doors"],
                    [-4, "NOT>"],
                    [-4, "OR>"]
                ]),
                true,
            ),
            (
                json!([[-4, "<XOR"], [0, "LINE"], [8, "Walls"], [-4, "XOR>"]]),
                false,
            ),
        ] {
            assert_eq!(holds(filter.clone(), &line), passes, "{filter}");
        }
        for wrong in [
            json!([[-4, "<OR"], [0, "ARC"]]),
            json!([[-4, "<OR"], [0, "ARC"], [-4, "AND>"]]),
            json!([[-4, "OR>"]]),
            json!([[-4, "=="], [0, "ARC"]]),
            json!([[-4, "<"]]),
        ] {
            let groups = serde_json::from_value(wrong.clone()).unwrap();
            assert!(Filter::of(groups).is_err(), "{wrong}");
        }
    }
}
