//! The reader: the text of a routine to values.

use std::collections::HashMap;

use crate::error::{Error, LIMIT, Result, SYNTAX};
use crate::value::Value;

/// The deepest nesting of lists the reader accepts.
pub const MAX_NESTING: usize = 500;

/// The most different symbols a run may name.
pub const MAX_SYMBOLS: usize = 1_000_000;

/// The names of the symbols. Names do not differ by case and are kept in capitals.
#[derive(Debug, Default)]
pub struct Symbols {
    names: Vec<Box<str>>,
    numbers: HashMap<Box<str>, u32>,
}

impl Symbols {
    /// The number of the symbol `name`.
    ///
    /// # Errors
    /// `lisp.limit` when there are too many symbols.
    pub fn intern(&mut self, name: &str) -> Result<u32> {
        let name = name.to_uppercase();
        if let Some(number) = self.numbers.get(name.as_str()) {
            return Ok(*number);
        }
        let number = u32::try_from(self.names.len())
            .ok()
            .filter(|_| self.names.len() < MAX_SYMBOLS)
            .ok_or_else(|| Error::new(LIMIT, "too many symbols"))?;
        self.names.push(name.clone().into());
        self.numbers.insert(name.into(), number);
        Ok(number)
    }

    /// The name of a symbol.
    #[must_use]
    pub fn name(&self, symbol: u32) -> &str {
        usize::try_from(symbol)
            .ok()
            .and_then(|index| self.names.get(index))
            .map_or("", |name| name)
    }
}

/// Reads values from a text, one after the other.
#[derive(Debug)]
pub struct Reader<'a> {
    text: &'a str,
    at: usize,
    line: usize,
}

/// The number `text` spells, if it does. A whole number too large for its kind is read as a real.
pub(crate) fn parse_number(text: &str) -> Option<Value> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || !digits.contains(|c: char| c.is_ascii_digit())
        || !digits
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return None;
    }
    if let Ok(whole) = text.parse::<i32>() {
        return Some(Value::Int(whole));
    }
    let real = text.parse::<f64>().ok()?;
    real.is_finite().then_some(Value::Real(real))
}

impl<'a> Reader<'a> {
    /// A reader of `text`.
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        Self {
            text: text.strip_prefix('\u{feff}').unwrap_or(text),
            at: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.text.get(self.at..)?.chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn wrong(&self, what: &str) -> Error {
        Error::new(SYNTAX, format!("{what} (line {})", self.line))
    }

    /// Skips spaces and comments. A comment runs from `;` to the end of the line, or from `;|` to
    /// `|;`.
    fn skip(&mut self) -> Result<()> {
        while let Some(c) = self.peek() {
            if c.is_whitespace() || c == '\u{1a}' {
                self.next();
            } else if c == ';' {
                self.next();
                if self.peek() == Some('|') {
                    let start = self.line;
                    self.next();
                    loop {
                        match self.next() {
                            Some('|') if self.peek() == Some(';') => {
                                self.next();
                                break;
                            }
                            Some(_) => {}
                            None => {
                                return Err(Error::new(
                                    SYNTAX,
                                    format!("a comment is not closed (line {start})"),
                                ));
                            }
                        }
                    }
                } else {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.next();
                    }
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    /// The next value and the line it starts on; `None` at the end of the text.
    ///
    /// # Errors
    /// `lisp.syntax` for a text that is not a value, `lisp.limit` for lists nested too deep.
    pub fn read(&mut self, symbols: &mut Symbols) -> Result<Option<(usize, Value)>> {
        self.skip()?;
        if self.peek().is_none() {
            return Ok(None);
        }
        let line = self.line;
        self.value(symbols, 0).map(|value| Some((line, value)))
    }

    fn value(&mut self, symbols: &mut Symbols, depth: usize) -> Result<Value> {
        if depth > MAX_NESTING {
            return Err(Error::new(LIMIT, "lists are nested too deep"));
        }
        self.skip()?;
        match self.peek() {
            None => Err(self.wrong("the text ends inside a list")),
            Some('(') => self.list(symbols, depth),
            Some(')') => Err(self.wrong("a closing parenthesis too many")),
            Some('\'') => {
                self.next();
                let quoted = self.value(symbols, depth + 1)?;
                let quote = Value::Symbol(symbols.intern("QUOTE")?);
                Ok(Value::list([quote, quoted].into_iter()))
            }
            Some('"') => self.string(),
            Some(_) => {
                let token = self.token();
                self.atom(symbols, token)
            }
        }
    }

    fn token(&mut self) -> &'a str {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '\'' | '"' | ';'))
        {
            self.next();
        }
        self.text.get(start..self.at).unwrap_or_default()
    }

    fn atom(&self, symbols: &mut Symbols, token: &str) -> Result<Value> {
        if token == "." {
            return Err(self.wrong("a dot outside a pair"));
        }
        if let Some(number) = parse_number(token) {
            return Ok(number);
        }
        if token.eq_ignore_ascii_case("nil") {
            return Ok(Value::Nil);
        }
        Ok(Value::Symbol(symbols.intern(token)?))
    }

    fn list(&mut self, symbols: &mut Symbols, depth: usize) -> Result<Value> {
        let start = self.line;
        self.next();
        let mut items = Vec::new();
        loop {
            self.skip()?;
            match self.peek() {
                None => {
                    return Err(Error::new(
                        SYNTAX,
                        format!("a list is not closed (line {start})"),
                    ));
                }
                Some(')') => {
                    self.next();
                    return Ok(Value::list(items.into_iter()));
                }
                Some('.') => {
                    let token = self.token();
                    if token != "." {
                        items.push(self.atom(symbols, token)?);
                        continue;
                    }
                    let tail = self.value(symbols, depth + 1)?;
                    self.skip()?;
                    if items.is_empty() || self.next() != Some(')') {
                        return Err(self.wrong("a pair needs one value on each side of its dot"));
                    }
                    return Ok(Value::list_with(items.into_iter(), tail));
                }
                Some(_) => items.push(self.value(symbols, depth + 1)?),
            }
        }
    }

    /// A string with its escapes: `\\`, `\"`, `\n`, `\r`, `\t`, `\e`, `\nnn` (octal) and
    /// `\U+XXXX`. Another escaped character stands for itself.
    fn string(&mut self) -> Result<Value> {
        let start = self.line;
        self.next();
        let mut out = String::new();
        while let Some(c) = self.next() {
            match c {
                '"' => return Ok(Value::text(out)),
                '\\' => {
                    let Some(escaped) = self.next() else { break };
                    match escaped {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'e' => out.push('\u{1b}'),
                        '0'..='7' => {
                            let mut code = escaped.to_digit(8).unwrap_or(0);
                            for _ in 0..2 {
                                let Some(digit) = self.peek().and_then(|c| c.to_digit(8)) else {
                                    break;
                                };
                                self.next();
                                code = code * 8 + digit;
                            }
                            out.extend(char::from_u32(code));
                        }
                        'U' if self.peek() == Some('+') => {
                            let digits = self.text.get(self.at + 1..self.at + 5);
                            let found = digits
                                .and_then(|d| u32::from_str_radix(d, 16).ok())
                                .and_then(char::from_u32);
                            if let Some(found) = found {
                                out.push(found);
                                self.at += 5;
                            } else {
                                out.push('U');
                            }
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        Err(Error::new(
            SYNTAX,
            format!("a string is not closed (line {start})"),
        ))
    }
}
