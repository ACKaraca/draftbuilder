//! The errors of a routine.

/// How an error may be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The routine may catch it.
    Plain,
    /// The routine ended itself with `exit` or `quit`.
    Exit,
    /// The run is over: the routine was stopped or used too much memory. It cannot be caught.
    Fatal,
}

/// An error that stops a routine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The stable code, for programs.
    pub code: &'static str,
    /// The text a routine's `*error*` function gets.
    pub text: String,
    /// How the error may be handled.
    pub kind: Kind,
    /// Whether the `*error*` function has already been told.
    pub(crate) told: bool,
    /// Whether the text names the file and the line.
    pub(crate) placed: bool,
}

/// The result of the interpreter's functions.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// An error a routine may catch.
    #[must_use]
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
            kind: Kind::Plain,
            told: false,
            placed: false,
        }
    }

    pub(crate) fn of_kind(kind: Kind, code: &'static str, text: impl Into<String>) -> Self {
        Self {
            kind,
            ..Self::new(code, text)
        }
    }

    /// An argument of the wrong type: `function` needs `wanted` and got the value printed as `got`.
    pub(crate) fn wrong(function: &str, wanted: &str, got: &str) -> Self {
        Self::new(TYPE, format!("{function}: needs {wanted}, got {got}"))
    }
}

/// An argument has the wrong type.
pub const TYPE: &str = "lisp.type";
/// An argument has the right type and a value that cannot be used.
pub const VALUE: &str = "lisp.value";
/// A function that is not defined was called.
pub const FUNCTION: &str = "lisp.function";
/// A function was called with too few or too many arguments.
pub const ARGUMENTS: &str = "lisp.arguments";
/// The text of the routine cannot be read.
pub const SYNTAX: &str = "lisp.syntax";
/// A limit on nesting, size or memory was reached.
pub const LIMIT: &str = "lisp.limit";
/// The routine ended itself.
pub const EXIT: &str = "lisp.exit";
/// The run was stopped from outside.
pub const STOPPED: &str = "lisp.stopped";
/// The user pressed Escape where the routine asked for something.
pub const CANCELLED: &str = "lisp.cancelled";
/// The drawing refused a request.
pub const DRAWING: &str = "lisp.drawing";
