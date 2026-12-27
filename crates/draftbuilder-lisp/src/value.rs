//! The values of a routine, and the count of the memory they hold.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::eval::{Builtin, Special};

thread_local! {
    /// The bytes the pairs, strings and functions of this thread hold.
    static LIVE: Cell<usize> = const { Cell::new(0) };
}

/// What a pair or a function is counted as.
const NODE_BYTES: usize = 64;

/// The bytes the values of this thread hold, as an estimate that grows and shrinks with them.
#[must_use]
pub fn live_bytes() -> usize {
    LIVE.get()
}

fn count(bytes: usize) {
    LIVE.set(LIVE.get().saturating_add(bytes));
}

fn uncount(bytes: usize) {
    // A thread that is ending has no counter left to correct.
    let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(bytes)));
}

/// A string.
#[derive(Debug)]
pub struct Text(Box<str>);

impl Text {
    /// The characters.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        uncount(NODE_BYTES + self.0.len());
    }
}

/// A pair: the cell lists are made of.
#[derive(Debug)]
pub struct Pair {
    /// The first part: the item of a list.
    pub car: Value,
    /// The second part: the rest of a list.
    pub cdr: Value,
}

/// A function a routine defined.
#[derive(Debug)]
pub struct Lambda {
    /// The parameters, by symbol.
    pub params: Vec<u32>,
    /// The local variables, by symbol.
    pub locals: Vec<u32>,
    /// The forms, as a list.
    pub body: Value,
}

/// The objects of a selection set, each once and in order.
#[derive(Debug, Default)]
pub struct Objects {
    items: Vec<Rc<str>>,
    known: HashSet<Rc<str>>,
}

impl Objects {
    /// The objects.
    #[must_use]
    pub fn items(&self) -> &[Rc<str>] {
        &self.items
    }

    /// Whether `object` is one of them.
    #[must_use]
    pub fn contains(&self, object: &str) -> bool {
        self.known.contains(object)
    }

    /// Adds `object` at the end, unless it is one of them.
    pub fn add(&mut self, object: Rc<str>) {
        if self.known.insert(Rc::clone(&object)) {
            count(NODE_BYTES + object.len());
            self.items.push(object);
        }
    }

    /// Takes `object` out; `false` when it is not one of them.
    pub fn remove(&mut self, object: &str) -> bool {
        let found = self.known.remove(object);
        if found {
            uncount(NODE_BYTES + object.len());
            self.items.retain(|item| **item != *object);
        }
        found
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        uncount(self.items.iter().map(|item| NODE_BYTES + item.len()).sum());
    }
}

/// A text file that a routine opened.
#[derive(Debug)]
pub enum File {
    /// The text of a file that is read, and where the next part starts.
    Read {
        /// The whole text.
        text: Rc<Text>,
        /// The first byte that is not read yet.
        at: usize,
    },
    /// A file that is written, by its number in the application.
    Write(u64),
    /// A file that is closed.
    Closed,
}

/// Moves a part that holds other parts to `pending`, so it is released there and not by recursion.
fn detach(slot: &mut Value, pending: &mut Vec<Value>) {
    if matches!(slot, Value::Pair(_) | Value::Lambda(_)) {
        pending.push(std::mem::replace(slot, Value::Nil));
    }
}

/// Releases `pending` without recursion: a list can be longer, and nested deeper, than the stack.
fn release(mut pending: Vec<Value>) {
    while let Some(value) = pending.pop() {
        match value {
            Value::Pair(pair) => {
                if let Some(mut pair) = Rc::into_inner(pair) {
                    detach(&mut pair.car, &mut pending);
                    detach(&mut pair.cdr, &mut pending);
                }
            }
            Value::Lambda(lambda) => {
                if let Some(mut lambda) = Rc::into_inner(lambda) {
                    detach(&mut lambda.body, &mut pending);
                }
            }
            _ => {}
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        uncount(NODE_BYTES);
        let mut pending = Vec::new();
        detach(&mut self.car, &mut pending);
        detach(&mut self.cdr, &mut pending);
        release(pending);
    }
}

impl Drop for Lambda {
    fn drop(&mut self) {
        uncount(NODE_BYTES);
        let mut pending = Vec::new();
        detach(&mut self.body, &mut pending);
        release(pending);
    }
}

/// A value. Copies share what they hold. Only a selection set and a file change after they are made,
/// and they hold no other values, so values never form a cycle.
#[derive(Debug, Clone)]
pub enum Value {
    /// Nothing, false, and the empty list.
    Nil,
    /// A whole number.
    Int(i32),
    /// A real number.
    Real(f64),
    /// A string.
    Text(Rc<Text>),
    /// A symbol, by its number in the interpreter.
    Symbol(u32),
    /// A pair, or a list.
    Pair(Rc<Pair>),
    /// A function of the library.
    Builtin(&'static Builtin),
    /// A form of the language that gets its arguments unevaluated.
    Special(&'static Special),
    /// A function a routine defined.
    Lambda(Rc<Lambda>),
    /// An object of the drawing, by its identifier.
    Entity(Rc<str>),
    /// A selection set.
    Set(Rc<RefCell<Objects>>),
    /// A file.
    File(Rc<RefCell<File>>),
    /// An error that `vl-catch-all-apply` caught, by its text.
    Caught(Rc<str>),
}

impl Value {
    /// A string value.
    #[must_use]
    pub fn text(text: impl Into<Box<str>>) -> Self {
        let text = text.into();
        count(NODE_BYTES + text.len());
        Self::Text(Rc::new(Text(text)))
    }

    /// The pair of `car` and `cdr`.
    #[must_use]
    pub fn pair(car: Self, cdr: Self) -> Self {
        count(NODE_BYTES);
        Self::Pair(Rc::new(Pair { car, cdr }))
    }

    /// The function with these parts.
    #[must_use]
    pub fn lambda(params: Vec<u32>, locals: Vec<u32>, body: Self) -> Self {
        count(NODE_BYTES);
        Self::Lambda(Rc::new(Lambda {
            params,
            locals,
            body,
        }))
    }

    /// The list of `items` that ends in `tail`.
    #[must_use]
    pub fn list_with(items: impl DoubleEndedIterator<Item = Self>, tail: Self) -> Self {
        items.rev().fold(tail, |rest, item| Self::pair(item, rest))
    }

    /// The list of `items`.
    #[must_use]
    pub fn list(items: impl DoubleEndedIterator<Item = Self>) -> Self {
        Self::list_with(items, Self::Nil)
    }

    /// Whether the value counts as true: everything but nil.
    #[must_use]
    pub fn truthy(&self) -> bool {
        !matches!(self, Self::Nil)
    }

    /// The items of a list. A tail that is not a list is left out.
    #[must_use]
    pub fn items(&self) -> Items<'_> {
        Items { rest: self }
    }
}

/// The items of a list ([`Value::items`]).
#[derive(Debug)]
pub struct Items<'a> {
    rest: &'a Value,
}

impl<'a> Items<'a> {
    /// The part that is not visited yet.
    #[must_use]
    pub fn rest(&self) -> &'a Value {
        self.rest
    }
}

impl<'a> Iterator for Items<'a> {
    type Item = &'a Value;

    fn next(&mut self) -> Option<&'a Value> {
        let Value::Pair(pair) = self.rest else {
            return None;
        };
        self.rest = &pair.cdr;
        Some(&pair.car)
    }
}

/// Whether two values are the same: equal numbers of any kind, equal strings, the same object, or
/// lists of the same parts. Numbers may differ by `fuzz`.
#[must_use]
pub fn equal(a: &Value, b: &Value, fuzz: f64) -> bool {
    let mut pending = vec![(a, b)];
    while let Some((a, b)) = pending.pop() {
        let same = match (a, b) {
            (Value::Pair(x), Value::Pair(y)) => {
                if !Rc::ptr_eq(x, y) {
                    pending.push((&x.cdr, &y.cdr));
                    pending.push((&x.car, &y.car));
                }
                true
            }
            _ => same_atom(a, b, fuzz),
        };
        if !same {
            return false;
        }
    }
    true
}

/// Whether two values other than lists are the same; two lists are when they are one list.
#[must_use]
pub fn same_atom(a: &Value, b: &Value, fuzz: f64) -> bool {
    match (a, b) {
        (Value::Nil, Value::Nil) => true,
        (Value::Int(x), Value::Int(y)) if fuzz == 0.0 => x == y,
        (Value::Text(x), Value::Text(y)) => x.as_str() == y.as_str(),
        (Value::Symbol(x), Value::Symbol(y)) => x == y,
        (Value::Pair(x), Value::Pair(y)) => Rc::ptr_eq(x, y),
        (Value::Lambda(x), Value::Lambda(y)) => Rc::ptr_eq(x, y),
        (Value::Set(x), Value::Set(y)) => Rc::ptr_eq(x, y),
        (Value::File(x), Value::File(y)) => Rc::ptr_eq(x, y),
        (Value::Builtin(x), Value::Builtin(y)) => x.name == y.name,
        (Value::Special(x), Value::Special(y)) => x.name == y.name,
        (Value::Entity(x), Value::Entity(y)) | (Value::Caught(x), Value::Caught(y)) => x == y,
        _ => match (number(a), number(b)) {
            // The same number is equal at any size; a difference needs the fuzz.
            #[expect(
                clippy::float_cmp,
                reason = "without a fuzz only the same number is equal"
            )]
            (Some(x), Some(y)) => x == y || (x - y).abs() <= fuzz,
            _ => false,
        },
    }
}

/// The value as a real number, when it is a number.
#[must_use]
pub fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(n) => Some(f64::from(*n)),
        Value::Real(n) => Some(*n),
        _ => None,
    }
}
