//! The interpreter of the Lisp dialect of drawing routines (DB-AUTO-015 to DB-AUTO-021, ADR-0005).
//!
//! [`eval::Interpreter`] reads and runs the text of a routine. It knows nothing about the drawing: what
//! a routine asks of it goes through [`host::Host`]. [`host::run`] is the program of the separate
//! process that runs a routine and sends those requests to the application as messages.
//!
//! A routine cannot take the process down: nesting is limited ([`eval::MAX_DEPTH`],
//! [`reader::MAX_NESTING`]), so is the memory its values hold ([`eval::MAX_LIVE_BYTES`]), and a
//! running routine stops when the application asks for it.
//!
//! Variables have dynamic scope: a function sees the variables of its callers. Whole numbers have 32
//! bits; a result that does not fit becomes a real number. Symbols do not differ by case.

mod drawing;
pub mod error;
pub mod eval;
mod files;
pub mod host;
mod input;
mod lists;
mod numbers;
mod objects;
pub mod print;
pub mod reader;
mod strings;
pub mod value;

pub use error::{Error, Result};
pub use strings::wildcard;
