//! Numbers: arithmetic, comparison and geometry.

use std::cmp::Ordering;

use crate::error::{Error, Result, VALUE};
use crate::eval::{Builtin, Interpreter, MANY, builtin};
use crate::value::{Value, number, same_atom};

/// The real number of an argument.
pub(crate) fn real(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<f64> {
    number(value).ok_or_else(|| i.wrong(function, "a number", value))
}

/// The whole number of an argument.
pub(crate) fn whole(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<i32> {
    match value {
        Value::Int(n) => Ok(*n),
        other => Err(i.wrong(function, "a whole number", other)),
    }
}

/// The coordinates of a point: two or three numbers.
pub(crate) fn point(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<Vec<f64>> {
    let mut items = value.items();
    let found: Option<Vec<f64>> = items.by_ref().take(4).map(number).collect();
    match found {
        Some(found) if (2..=3).contains(&found.len()) && !items.rest().truthy() => Ok(found),
        _ => Err(i.wrong(function, "a point", value)),
    }
}

fn point_value(point: &[f64]) -> Value {
    Value::list(point.iter().map(|n| Value::Real(*n)))
}

/// A real result; a result that is not a number is an error.
fn finite(function: &str, value: f64) -> Result<Value> {
    if value.is_finite() {
        Ok(Value::Real(value))
    } else {
        Err(Error::new(VALUE, format!("{function}: no such number")))
    }
}

/// A whole result, or a real one when it does not fit.
fn fitted(value: i64) -> Value {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the operands have 32 bits, so the result is exact enough"
    )]
    i32::try_from(value).map_or(Value::Real(value as f64), Value::Int)
}

/// Folds the arguments with `ints` while all are whole, with `reals` as soon as one is not.
fn fold(
    i: &Interpreter<'_>,
    function: &str,
    a: &[Value],
    ints: fn(i64, i64) -> Option<i64>,
    reals: fn(f64, f64) -> f64,
) -> Result<Value> {
    let Some((first, rest)) = a.split_first() else {
        return Ok(Value::Int(0));
    };
    real(i, function, first)?;
    let mut total = first.clone();
    for next in rest {
        let y = real(i, function, next)?;
        total = match (&total, next) {
            (Value::Int(x), Value::Int(y)) => ints(i64::from(*x), i64::from(*y))
                .map(fitted)
                .ok_or_else(|| Error::new(VALUE, format!("{function}: division by zero")))?,
            _ => finite(function, reals(number(&total).unwrap_or(0.0), y))?,
        };
    }
    Ok(total)
}

fn add(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "+", a, |x, y| Some(x + y), |x, y| x + y)
}

fn subtract(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    if a.len() == 1 {
        return fold(
            i,
            "-",
            &[Value::Int(0), a[0].clone()],
            |x, y| Some(x - y),
            |x, y| x - y,
        );
    }
    fold(i, "-", a, |x, y| Some(x - y), |x, y| x - y)
}

fn multiply(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "*", a, |x, y| Some(x * y), |x, y| x * y)
}

fn divide(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "/", a, i64::checked_div, |x, y| x / y)
}

fn remainder(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "REM", a, i64::checked_rem, |x, y| x % y)
}

fn maximum(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "MAX", a, |x, y| Some(x.max(y)), f64::max)
}

fn minimum(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    fold(i, "MIN", a, |x, y| Some(x.min(y)), f64::min)
}

fn increment(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    add(i, &[a[0].clone(), Value::Int(1)])
}

fn decrement(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    subtract(i, &[a[0].clone(), Value::Int(1)])
}

fn absolute(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    match &a[0] {
        Value::Int(n) => Ok(fitted(i64::from(*n).abs())),
        other => Ok(Value::Real(real(i, "ABS", other)?.abs())),
    }
}

fn greatest_divisor(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut x = i64::from(whole(i, "GCD", &a[0])?).abs();
    let mut y = i64::from(whole(i, "GCD", &a[1])?).abs();
    while y != 0 {
        (x, y) = (y, x % y);
    }
    Ok(fitted(x))
}

fn fix(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let value = real(i, "FIX", &a[0])?.trunc();
    if value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX) {
        #[expect(clippy::cast_possible_truncation, reason = "the range was checked")]
        return Ok(Value::Int(value as i32));
    }
    Ok(Value::Real(value))
}

fn float(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::Real(real(i, "FLOAT", &a[0])?))
}

fn root(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    finite("SQRT", real(i, "SQRT", &a[0])?.sqrt())
}

fn power(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    if let (Value::Int(x), Value::Int(y)) = (&a[0], &a[1])
        && let Ok(y) = u32::try_from(*y)
        && let Some(result) = x.checked_pow(y)
    {
        return Ok(Value::Int(result));
    }
    finite(
        "EXPT",
        real(i, "EXPT", &a[0])?.powf(real(i, "EXPT", &a[1])?),
    )
}

fn exponential(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    finite("EXP", real(i, "EXP", &a[0])?.exp())
}

fn logarithm(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    finite("LOG", real(i, "LOG", &a[0])?.ln())
}

fn sine(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    finite("SIN", real(i, "SIN", &a[0])?.sin())
}

fn cosine(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    finite("COS", real(i, "COS", &a[0])?.cos())
}

fn arc_tangent(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let y = real(i, "ATAN", &a[0])?;
    match a.get(1) {
        Some(x) => finite("ATAN", y.atan2(real(i, "ATAN", x)?)),
        None => finite("ATAN", y.atan()),
    }
}

fn bits(
    i: &Interpreter<'_>,
    function: &str,
    a: &[Value],
    start: i32,
    join: fn(i32, i32) -> i32,
) -> Result<Value> {
    a.iter()
        .try_fold(start, |all, next| Ok(join(all, whole(i, function, next)?)))
        .map(Value::Int)
}

fn bits_and(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    bits(i, "LOGAND", a, -1, |x, y| x & y)
}

fn bits_or(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    bits(i, "LOGIOR", a, 0, |x, y| x | y)
}

fn bits_not(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(Value::Int(!whole(i, "~", &a[0])?))
}

fn shift(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let bits = whole(i, "LSH", &a[0])?.cast_unsigned();
    let by = whole(i, "LSH", &a[1])?;
    let shifted = if by >= 0 {
        bits.checked_shl(by.unsigned_abs())
    } else {
        bits.checked_shr(by.unsigned_abs())
    };
    Ok(Value::Int(shifted.unwrap_or(0).cast_signed()))
}

fn number_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(number(&a[0]).is_some()))
}

fn zero_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let zero = real(i, "ZEROP", &a[0])? == 0.0;
    Ok(i.truth(zero))
}

fn minus_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let below = real(i, "MINUSP", &a[0])? < 0.0;
    Ok(i.truth(below))
}

/// Whether the arguments are the same numbers or the same strings, each next to each.
fn same_neighbors(a: &[Value]) -> impl Iterator<Item = bool> + '_ {
    a.windows(2).map(|w| same_atom(&w[0], &w[1], 0.0))
}

fn equals(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(same_neighbors(a).all(|same| same)))
}

fn differs(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(same_neighbors(a).all(|same| !same)))
}

/// Whether every argument is in the wanted order with the next: numbers by size, strings by their
/// characters.
fn ordered(
    i: &Interpreter<'_>,
    function: &str,
    a: &[Value],
    wanted: fn(Ordering) -> bool,
) -> Result<Value> {
    for pair in a.windows(2) {
        let order = match (&pair[0], &pair[1]) {
            (Value::Text(x), Value::Text(y)) => x.as_str().cmp(y.as_str()),
            // Adding zero makes minus zero plain zero.
            (x, y) => (real(i, function, x)? + 0.0).total_cmp(&(real(i, function, y)? + 0.0)),
        };
        if !wanted(order) {
            return Ok(Value::Nil);
        }
    }
    Ok(i.truth(true))
}

fn less(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ordered(i, "<", a, Ordering::is_lt)
}

fn less_or_equal(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ordered(i, "<=", a, Ordering::is_le)
}

fn greater(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ordered(i, ">", a, Ordering::is_gt)
}

fn greater_or_equal(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    ordered(i, ">=", a, Ordering::is_ge)
}

fn distance(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (p, q) = (point(i, "DISTANCE", &a[0])?, point(i, "DISTANCE", &a[1])?);
    // Two flat points, or a flat one and one in space, are measured in the plane.
    finite(
        "DISTANCE",
        p.iter()
            .zip(&q)
            .map(|(x, y)| x - y)
            .fold(0.0, |sum: f64, d| sum.hypot(d)),
    )
}

fn angle(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let (p, q) = (point(i, "ANGLE", &a[0])?, point(i, "ANGLE", &a[1])?);
    let angle = (q[1] - p[1]).atan2(q[0] - p[0]);
    finite(
        "ANGLE",
        if angle < 0.0 {
            angle + std::f64::consts::TAU
        } else {
            angle
        },
    )
}

fn polar(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let mut p = point(i, "POLAR", &a[0])?;
    let (angle, distance) = (real(i, "POLAR", &a[1])?, real(i, "POLAR", &a[2])?);
    p[0] += distance * angle.cos();
    p[1] += distance * angle.sin();
    Ok(point_value(&p))
}

fn intersection(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let p = a[..4]
        .iter()
        .map(|v| point(i, "INTERS", v))
        .collect::<Result<Vec<_>>>()?;
    let bounded = a.get(4).is_none_or(Value::truthy);
    let (dx1, dy1) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
    let (dx2, dy2) = (p[3][0] - p[2][0], p[3][1] - p[2][1]);
    let cross = dx1 * dy2 - dy1 * dx2;
    // Parallel lines: the sine of the angle between them is within the rounding of the inputs.
    if cross.abs() <= 1e-12 * dx1.hypot(dy1) * dx2.hypot(dy2) {
        return Ok(Value::Nil);
    }
    let (ox, oy) = (p[2][0] - p[0][0], p[2][1] - p[0][1]);
    let along_first = (ox * dy2 - oy * dx2) / cross;
    let along_second = (ox * dy1 - oy * dx1) / cross;
    let inside = |t: f64| (-1e-9..=1.0 + 1e-9).contains(&t);
    if bounded && !(inside(along_first) && inside(along_second)) {
        return Ok(Value::Nil);
    }
    let mut found = vec![p[0][0] + along_first * dx1, p[0][1] + along_first * dy1];
    if p.iter().all(|p| p.len() == 3) {
        found.push(p[0][2] + along_first * (p[1][2] - p[0][2]));
    }
    Ok(point_value(&found))
}

/// The functions of this module.
pub(crate) static FUNCTIONS: &[Builtin] = &[
    builtin("+", 0, MANY, add),
    builtin("-", 1, MANY, subtract),
    builtin("*", 0, MANY, multiply),
    builtin("/", 1, MANY, divide),
    builtin("REM", 1, MANY, remainder),
    builtin("MAX", 1, MANY, maximum),
    builtin("MIN", 1, MANY, minimum),
    builtin("1+", 1, 1, increment),
    builtin("1-", 1, 1, decrement),
    builtin("ABS", 1, 1, absolute),
    builtin("GCD", 2, 2, greatest_divisor),
    builtin("FIX", 1, 1, fix),
    builtin("FLOAT", 1, 1, float),
    builtin("SQRT", 1, 1, root),
    builtin("EXPT", 2, 2, power),
    builtin("EXP", 1, 1, exponential),
    builtin("LOG", 1, 1, logarithm),
    builtin("SIN", 1, 1, sine),
    builtin("COS", 1, 1, cosine),
    builtin("ATAN", 1, 2, arc_tangent),
    builtin("LOGAND", 0, MANY, bits_and),
    builtin("LOGIOR", 0, MANY, bits_or),
    builtin("~", 1, 1, bits_not),
    builtin("LSH", 2, 2, shift),
    builtin("NUMBERP", 1, 1, number_p),
    builtin("ZEROP", 1, 1, zero_p),
    builtin("MINUSP", 1, 1, minus_p),
    builtin("=", 1, MANY, equals),
    builtin("/=", 1, MANY, differs),
    builtin("<", 1, MANY, less),
    builtin("<=", 1, MANY, less_or_equal),
    builtin(">", 1, MANY, greater),
    builtin(">=", 1, MANY, greater_or_equal),
    builtin("DISTANCE", 2, 2, distance),
    builtin("ANGLE", 2, 2, angle),
    builtin("POLAR", 3, 3, polar),
    builtin("INTERS", 4, 5, intersection),
];
