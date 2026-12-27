//! The evaluator: symbols with dynamic scope, the forms of the language, calls and errors.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::error::{ARGUMENTS, Error, FUNCTION, Kind, LIMIT, Result, STOPPED, TYPE};
use crate::host::Host;
use crate::print::print;
use crate::reader::{Reader, Symbols};
use crate::value::{Lambda, Value, live_bytes};

/// The deepest nesting of calls. [`STACK_BYTES`] of stack hold it.
pub const MAX_DEPTH: usize = 10_000;

/// The stack a thread needs to run a routine.
pub const STACK_BYTES: usize = 256 * 1024 * 1024;

/// The most memory the values of a routine may hold, in bytes.
pub const MAX_LIVE_BYTES: usize = 512 * 1024 * 1024;

/// The nesting that is kept for the `*error*` function when the limit was reached.
const SPARE_DEPTH: usize = 200;

/// The code of a library function.
pub type Run = fn(&mut Interpreter<'_>, &[Value]) -> Result<Value>;

/// A function of the library.
#[derive(Debug)]
pub struct Builtin {
    /// The name, in capitals.
    pub name: &'static str,
    /// The fewest arguments.
    pub min: usize,
    /// The most arguments.
    pub max: usize,
    /// The code.
    pub run: Run,
}

/// A form that gets its arguments unevaluated.
#[derive(Debug)]
pub struct Special {
    /// The name, in capitals.
    pub name: &'static str,
    /// The code. It gets the list of the arguments.
    pub run: fn(&mut Interpreter<'_>, &Value) -> Result<Value>,
}

/// A request to a running routine from outside, which it sees at its next step.
#[derive(Debug, Default)]
pub struct Signal(AtomicU8);

const INTERRUPT: u8 = 1;
const STOP: u8 = 2;

impl Signal {
    /// Ends the run for good: the routine cannot catch it.
    pub fn stop(&self) {
        self.0.store(STOP, Ordering::Relaxed);
    }

    /// Ends the call that runs now with an error. What was defined stays, so the next call can run.
    pub fn interrupt(&self) {
        // A stop is not taken back.
        let _ = self
            .0
            .compare_exchange(0, INTERRUPT, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// Takes back an interrupt that no call has seen.
    pub(crate) fn clear(&self) {
        let _ = self
            .0
            .compare_exchange(INTERRUPT, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// The interpreter of one drawing: its symbols and their values.
pub struct Interpreter<'h> {
    pub(crate) symbols: Symbols,
    values: Vec<Value>,
    pub(crate) host: &'h mut dyn Host,
    signal: Arc<Signal>,
    depth: usize,
    /// How many `vl-catch-all-apply` calls are running.
    catching: usize,
    /// Whether the `*error*` function is running.
    telling: bool,
    pub(crate) truth: Value,
    error_symbol: u32,
    /// The settings that DraftBuilder does not have, with the values a routine gave them.
    pub(crate) unknown_settings: std::collections::BTreeMap<String, Value>,
    /// What `initget` said for the next question.
    pub(crate) restriction: Option<(i32, String)>,
    /// What `entmake` and `tblnext` go on with.
    pub(crate) objects: crate::objects::State,
}

impl std::fmt::Debug for Interpreter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interpreter").finish_non_exhaustive()
    }
}

/// The number of parts of a parameter list before and after its slash.
fn split_parameters(value: &Value, symbols: &Symbols) -> Result<(Vec<u32>, Vec<u32>)> {
    let mut lists = (Vec::new(), Vec::new());
    let mut local = false;
    for item in value.items() {
        let Value::Symbol(symbol) = item else {
            return Err(Error::new(TYPE, "a parameter must be a symbol"));
        };
        if symbols.name(*symbol) == "/" {
            local = true;
        } else if local {
            lists.1.push(*symbol);
        } else {
            lists.0.push(*symbol);
        }
    }
    Ok(lists)
}

impl<'h> Interpreter<'h> {
    /// An interpreter with the library. `signal` ends a running routine.
    ///
    /// # Errors
    /// None in practice: the library has fewer symbols than the limit.
    pub fn new(host: &'h mut dyn Host, signal: Arc<Signal>) -> Result<Self> {
        let mut symbols = Symbols::default();
        let truth = Value::Symbol(symbols.intern("T")?);
        let error_symbol = symbols.intern("*ERROR*")?;
        let mut interpreter = Self {
            symbols,
            values: Vec::new(),
            host,
            signal,
            depth: 0,
            catching: 0,
            telling: false,
            truth: truth.clone(),
            error_symbol,
            unknown_settings: std::collections::BTreeMap::new(),
            restriction: None,
            objects: crate::objects::State::default(),
        };
        interpreter.define("T", truth)?;
        interpreter.define("PI", Value::Real(std::f64::consts::PI))?;
        interpreter.define("PAUSE", Value::text("\\"))?;
        for special in SPECIALS {
            interpreter.define(special.name, Value::Special(special))?;
        }
        for table in [
            crate::numbers::FUNCTIONS,
            crate::lists::FUNCTIONS,
            crate::lists::PATHS,
            crate::strings::FUNCTIONS,
            crate::drawing::FUNCTIONS,
            crate::input::FUNCTIONS,
            crate::objects::FUNCTIONS,
            crate::files::FUNCTIONS,
            FUNCTIONS,
        ] {
            for builtin in table {
                interpreter.define(builtin.name, Value::Builtin(builtin))?;
            }
        }
        Ok(interpreter)
    }

    fn define(&mut self, name: &str, value: Value) -> Result<()> {
        let symbol = self.symbols.intern(name)?;
        self.set(symbol, value);
        Ok(())
    }

    /// The value of a symbol; nil when it has none.
    pub(crate) fn get(&self, symbol: u32) -> Value {
        usize::try_from(symbol)
            .ok()
            .and_then(|index| self.values.get(index))
            .cloned()
            .unwrap_or(Value::Nil)
    }

    /// Sets a symbol and returns the value it had.
    pub(crate) fn set(&mut self, symbol: u32, value: Value) -> Value {
        let Ok(index) = usize::try_from(symbol) else {
            return Value::Nil;
        };
        if self.values.len() <= index {
            self.values.resize(index + 1, Value::Nil);
        }
        std::mem::replace(&mut self.values[index], value)
    }

    /// The value as text ([`print`]).
    #[must_use]
    pub fn print(&self, value: &Value, quoted: bool) -> String {
        print(&self.symbols, value, quoted)
    }

    /// T or nil.
    pub(crate) fn truth(&self, yes: bool) -> Value {
        if yes { self.truth.clone() } else { Value::Nil }
    }

    /// The error of an argument of the wrong type.
    pub(crate) fn wrong(&self, function: &str, wanted: &str, got: &Value) -> Error {
        let mut got = self.print(got, true);
        if let Some((end, _)) = got.char_indices().nth(80) {
            got.truncate(end);
            got.push_str("...");
        }
        Error::wrong(function, wanted, &got)
    }

    /// Refuses to go on when the run was stopped or holds too much memory.
    pub(crate) fn check(&self) -> Result<()> {
        match self.signal.0.load(Ordering::Relaxed) {
            0 => {}
            INTERRUPT => {
                self.signal.clear();
                return Err(Error::new(STOPPED, "stopped"));
            }
            _ => return Err(Error::of_kind(Kind::Fatal, STOPPED, "stopped")),
        }
        if live_bytes() > MAX_LIVE_BYTES {
            return Err(Error::of_kind(Kind::Fatal, LIMIT, "out of memory"));
        }
        Ok(())
    }

    /// The names of the commands the routines defined: the functions named `C:NAME`, without the
    /// prefix, in the order they were first named.
    #[must_use]
    pub fn commands(&self) -> Vec<&str> {
        self.values
            .iter()
            .zip(0..)
            .filter(|(value, _)| matches!(value, Value::Lambda(_)))
            .filter_map(|(_, symbol)| self.symbols.name(symbol).strip_prefix("C:"))
            .collect()
    }

    /// Reads and evaluates `text`, the routine named `name`, and returns its last value.
    ///
    /// # Errors
    /// The first error, with the line of the form it happened in.
    pub fn load(&mut self, name: &str, text: &str) -> Result<Value> {
        let mut reader = Reader::new(text);
        let mut last = Value::Nil;
        while let Some((line, form)) = reader.read(&mut self.symbols)? {
            last = self.eval(&form).map_err(|mut error| {
                if error.kind != Kind::Exit && !error.placed {
                    error.placed = true;
                    error.text = format!("{} ({name}, line {line})", error.text);
                }
                error
            })?;
        }
        Ok(last)
    }

    /// The value of `form`.
    ///
    /// # Errors
    /// Any error of the routine. Its `*error*` function was called with the text, while the local
    /// variables still had their values, unless `vl-catch-all-apply` will catch the error.
    pub fn eval(&mut self, form: &Value) -> Result<Value> {
        match form {
            Value::Symbol(symbol) => Ok(self.get(*symbol)),
            Value::Pair(pair) => {
                let result = self.nested(|i| {
                    i.check()?;
                    i.call_form(&pair.car, &pair.cdr)
                });
                result.map_err(|error| self.tell(error))
            }
            other => Ok(other.clone()),
        }
    }

    /// Runs one more level of nesting, unless there are too many.
    fn nested<T>(&mut self, run: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let spare = if self.telling { SPARE_DEPTH } else { 0 };
        if self.depth >= MAX_DEPTH + spare {
            return Err(Error::new(LIMIT, "calls are nested too deep"));
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }

    /// Calls the `*error*` function of the routine for an error that nothing will catch.
    fn tell(&mut self, mut error: Error) -> Error {
        if error.told || self.telling || self.catching > 0 || error.kind == Kind::Fatal {
            return error;
        }
        error.told = true;
        let function = self.get(self.error_symbol);
        if function.truthy() {
            self.telling = true;
            let told = self.apply(&function, vec![Value::text(error.text.clone())]);
            self.telling = false;
            // An error of the function itself is only told: the first error is the one that counts.
            if let Err(second) = told
                && second.kind != Kind::Exit
            {
                let _ = self.host.print(&format!("\n*error*: {}\n", second.text));
            }
        }
        error
    }

    /// Evaluates the call of `head` with the argument forms `rest`.
    fn call_form(&mut self, head: &Value, rest: &Value) -> Result<Value> {
        let function = self.function(head)?;
        if let Value::Special(special) = function {
            return (special.run)(self, rest);
        }
        let mut args = Vec::new();
        for form in rest.items() {
            args.push(self.eval(form)?);
        }
        self.call(&function, head, args)
    }

    /// The function `head` names or spells.
    fn function(&mut self, head: &Value) -> Result<Value> {
        let found = match head {
            Value::Symbol(symbol) => self.get(*symbol),
            Value::Pair(_) => self.eval(head)?,
            other => other.clone(),
        };
        match found {
            Value::Builtin(_) | Value::Special(_) | Value::Lambda(_) => Ok(found),
            // A list that spells a function, as older routines build them.
            Value::Pair(ref pair) if matches!(pair.car, Value::Symbol(s) if self.symbols.name(s) == "LAMBDA") => {
                self.eval(&found)
            }
            _ => Err(Error::new(
                FUNCTION,
                format!("no function named {}", self.print(head, true)),
            )),
        }
    }

    /// Calls `function` (a function, its name, or a list that spells one) with `args`.
    ///
    /// # Errors
    /// The errors of the call.
    pub fn apply(&mut self, function: &Value, args: Vec<Value>) -> Result<Value> {
        self.nested(|i| {
            let found = i.function(function)?;
            i.call(&found, function, args)
        })
    }

    fn call(&mut self, function: &Value, head: &Value, args: Vec<Value>) -> Result<Value> {
        let count = |got: usize| {
            Error::new(
                ARGUMENTS,
                format!(
                    "{}: wrong number of arguments ({got})",
                    self.print(head, true)
                ),
            )
        };
        match function {
            Value::Builtin(builtin) => {
                if args.len() < builtin.min || args.len() > builtin.max {
                    return Err(count(args.len()));
                }
                (builtin.run)(self, &args)
            }
            Value::Lambda(lambda) => {
                if args.len() != lambda.params.len() {
                    return Err(count(args.len()));
                }
                self.call_lambda(lambda, args)
            }
            _ => Err(Error::new(
                FUNCTION,
                format!("{} cannot be called this way", self.print(head, true)),
            )),
        }
    }

    fn call_lambda(&mut self, lambda: &Rc<Lambda>, args: Vec<Value>) -> Result<Value> {
        let mut saved = Vec::with_capacity(lambda.params.len() + lambda.locals.len());
        for (symbol, value) in lambda.params.iter().zip(args) {
            saved.push((*symbol, self.set(*symbol, value)));
        }
        for symbol in &lambda.locals {
            // A parameter that is listed again as a local variable keeps its argument.
            if !lambda.params.contains(symbol) {
                saved.push((*symbol, self.set(*symbol, Value::Nil)));
            }
        }
        let result = self.progn(&lambda.body);
        for (symbol, value) in saved.into_iter().rev() {
            self.set(symbol, value);
        }
        result
    }

    /// Evaluates the forms of a list and returns the last value.
    fn progn(&mut self, forms: &Value) -> Result<Value> {
        let mut last = Value::Nil;
        for form in forms.items() {
            last = self.eval(form)?;
        }
        Ok(last)
    }
}

/// The symbol a routine may set.
fn settable(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<u32> {
    match value {
        Value::Symbol(symbol) if i.symbols.name(*symbol) != "T" => Ok(*symbol),
        other => Err(i.wrong(function, "a symbol", other)),
    }
}

/// The argument form number `index`; nil when it is missing.
fn argument(args: &Value, index: usize) -> &Value {
    args.items().nth(index).unwrap_or(&Value::Nil)
}

/// The rest of `args` after `count` items.
fn after(args: &Value, count: usize) -> &Value {
    let mut items = args.items();
    for _ in 0..count {
        items.next();
    }
    items.rest()
}

fn form_quote(_: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    Ok(argument(args, 0).clone())
}

fn form_function(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    match argument(args, 0) {
        list @ Value::Pair(_) => i.eval(list),
        other => Ok(other.clone()),
    }
}

fn form_setq(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let mut last = Value::Nil;
    let mut items = args.items();
    while let Some(name) = items.next() {
        let symbol = settable(i, "SETQ", name)?;
        let form = items
            .next()
            .ok_or_else(|| Error::new(ARGUMENTS, "SETQ: a symbol without a value"))?;
        last = i.eval(form)?;
        i.set(symbol, last.clone());
    }
    Ok(last)
}

fn form_if(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let chosen = if i.eval(argument(args, 0))?.truthy() {
        1
    } else {
        2
    };
    i.eval(argument(args, chosen))
}

fn form_cond(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    for clause in args.items() {
        let test = i.eval(argument(clause, 0))?;
        if test.truthy() {
            let forms = after(clause, 1);
            return if forms.truthy() {
                i.progn(forms)
            } else {
                Ok(test)
            };
        }
    }
    Ok(Value::Nil)
}

fn form_and(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    for form in args.items() {
        if !i.eval(form)?.truthy() {
            return Ok(Value::Nil);
        }
    }
    Ok(i.truth.clone())
}

fn form_or(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    for form in args.items() {
        if i.eval(form)?.truthy() {
            return Ok(i.truth.clone());
        }
    }
    Ok(Value::Nil)
}

fn form_while(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let mut last = Value::Nil;
    while i.eval(argument(args, 0))?.truthy() {
        i.check()?;
        last = i.progn(after(args, 1))?;
    }
    Ok(last)
}

fn form_repeat(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let count = i.eval(argument(args, 0))?;
    let Value::Int(count) = count else {
        return Err(i.wrong("REPEAT", "a whole number", &count));
    };
    let mut last = Value::Nil;
    for _ in 0..count {
        i.check()?;
        last = i.progn(after(args, 1))?;
    }
    Ok(last)
}

fn form_foreach(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let symbol = settable(i, "FOREACH", argument(args, 0))?;
    let list = i.eval(argument(args, 1))?;
    if !matches!(list, Value::Nil | Value::Pair(_)) {
        return Err(i.wrong("FOREACH", "a list", &list));
    }
    let before = i.get(symbol);
    let mut last = Ok(Value::Nil);
    for item in list.items() {
        i.set(symbol, item.clone());
        last = i.check().and_then(|()| i.progn(after(args, 2)));
        if last.is_err() {
            break;
        }
    }
    i.set(symbol, before);
    last
}

fn form_progn(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    i.progn(args)
}

fn form_defun(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let name = argument(args, 0);
    let symbol = settable(i, "DEFUN", name)?;
    let (params, locals) = split_parameters(argument(args, 1), &i.symbols)?;
    let lambda = Value::lambda(params, locals, after(args, 2).clone());
    i.set(symbol, lambda);
    Ok(name.clone())
}

fn form_lambda(i: &mut Interpreter<'_>, args: &Value) -> Result<Value> {
    let (params, locals) = split_parameters(argument(args, 0), &i.symbols)?;
    Ok(Value::lambda(params, locals, after(args, 1).clone()))
}

/// The forms of the language.
static SPECIALS: &[Special] = &[
    special("QUOTE", form_quote),
    special("FUNCTION", form_function),
    special("SETQ", form_setq),
    special("IF", form_if),
    special("COND", form_cond),
    special("AND", form_and),
    special("OR", form_or),
    special("WHILE", form_while),
    special("REPEAT", form_repeat),
    special("FOREACH", form_foreach),
    special("PROGN", form_progn),
    special("DEFUN", form_defun),
    special("LAMBDA", form_lambda),
];

const fn special(
    name: &'static str,
    run: fn(&mut Interpreter<'_>, &Value) -> Result<Value>,
) -> Special {
    Special { name, run }
}

/// A row of a function table.
pub(crate) const fn builtin(name: &'static str, min: usize, max: usize, run: Run) -> Builtin {
    Builtin {
        name,
        min,
        max,
        run,
    }
}

/// Any number of arguments.
pub(crate) const MANY: usize = usize::MAX;

fn list_argument(i: &Interpreter<'_>, function: &str, value: &Value) -> Result<Vec<Value>> {
    match value {
        Value::Nil | Value::Pair(_) => Ok(value.items().cloned().collect()),
        other => Err(i.wrong(function, "a list", other)),
    }
}

fn eval(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    i.eval(&a[0])
}

fn set(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let symbol = settable(i, "SET", &a[0])?;
    i.set(symbol, a[1].clone());
    Ok(a[1].clone())
}

fn apply(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let args = list_argument(i, "APPLY", &a[1])?;
    i.apply(&a[0], args)
}

fn mapcar(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let lists = a[1..]
        .iter()
        .map(|list| list_argument(i, "MAPCAR", list))
        .collect::<Result<Vec<_>>>()?;
    let count = lists.iter().map(Vec::len).min().unwrap_or(0);
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        i.check()?;
        let args = lists.iter().map(|list| list[index].clone()).collect();
        out.push(i.apply(&a[0], args)?);
    }
    Ok(Value::list(out.into_iter()))
}

fn catch_all(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let args = match a.get(1) {
        Some(list) => list_argument(i, "VL-CATCH-ALL-APPLY", list)?,
        None => Vec::new(),
    };
    i.catching += 1;
    let result = i.apply(&a[0], args);
    i.catching -= 1;
    match result {
        Err(error) if error.kind != Kind::Fatal => Ok(Value::Caught(error.text.into())),
        other => other,
    }
}

fn caught_p(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    Ok(i.truth(matches!(a[0], Value::Caught(_))))
}

fn caught_message(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    match &a[0] {
        Value::Caught(text) => Ok(Value::text(&**text)),
        other => Err(i.wrong("VL-CATCH-ALL-ERROR-MESSAGE", "a caught error", other)),
    }
}

fn exit(_: &mut Interpreter<'_>, _: &[Value]) -> Result<Value> {
    // Routines compare this text to tell their own end from a fault.
    Err(Error::of_kind(
        Kind::Exit,
        crate::error::EXIT,
        "quit / exit abort",
    ))
}

fn read(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let Value::Text(text) = &a[0] else {
        return Err(i.wrong("READ", "a string", &a[0]));
    };
    let read = Reader::new(text.as_str()).read(&mut i.symbols)?;
    Ok(read.map_or(Value::Nil, |(_, value)| value))
}

fn load(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let Value::Text(path) = &a[0] else {
        return Err(i.wrong("LOAD", "a string", &a[0]));
    };
    match i.host.source(path.as_str()) {
        Ok(text) => {
            // The file reads and runs inside the call, so its nesting counts too.
            i.load(path.as_str(), &text)
        }
        Err(error) => match a.get(1) {
            Some(other) if error.kind == Kind::Plain => Ok(other.clone()),
            _ => Err(error),
        },
    }
}

fn type_of(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let name = match &a[0] {
        Value::Nil => return Ok(Value::Nil),
        Value::Int(_) => "INT",
        Value::Real(_) => "REAL",
        Value::Text(_) => "STR",
        Value::Symbol(_) => "SYM",
        Value::Pair(_) => "LIST",
        Value::Builtin(_) | Value::Special(_) => "SUBR",
        Value::Lambda(_) => "USUBR",
        Value::Entity(_) => "ENAME",
        Value::Set(_) => "PICKSET",
        Value::File(_) => "FILE",
        Value::Caught(_) => "VL-CATCH-ALL-APPLY-ERROR",
    };
    Ok(Value::Symbol(i.symbols.intern(name)?))
}

fn boundp(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    let bound = matches!(a[0], Value::Symbol(symbol) if i.get(symbol).truthy());
    Ok(i.truth(bound))
}

fn symbol_name(i: &mut Interpreter<'_>, a: &[Value]) -> Result<Value> {
    match &a[0] {
        Value::Symbol(symbol) => Ok(Value::text(i.symbols.name(*symbol))),
        other => Err(i.wrong("VL-SYMBOL-NAME", "a symbol", other)),
    }
}

fn nothing(_: &mut Interpreter<'_>, _: &[Value]) -> Result<Value> {
    Ok(Value::Nil)
}

/// The functions that need the evaluator.
static FUNCTIONS: &[Builtin] = &[
    builtin("EVAL", 1, 1, eval),
    builtin("SET", 2, 2, set),
    builtin("APPLY", 2, 2, apply),
    builtin("MAPCAR", 2, MANY, mapcar),
    builtin("VL-CATCH-ALL-APPLY", 1, 2, catch_all),
    builtin("VL-CATCH-ALL-ERROR-P", 1, 1, caught_p),
    builtin("VL-CATCH-ALL-ERROR-MESSAGE", 1, 1, caught_message),
    builtin("EXIT", 0, 0, exit),
    builtin("QUIT", 0, 0, exit),
    builtin("READ", 1, 1, read),
    builtin("LOAD", 1, 2, load),
    builtin("TYPE", 1, 1, type_of),
    builtin("BOUNDP", 1, 1, boundp),
    builtin("VL-SYMBOL-NAME", 1, 1, symbol_name),
    // The extension functions are always there; loading them does nothing.
    builtin("VL-LOAD-COM", 0, 0, nothing),
];
