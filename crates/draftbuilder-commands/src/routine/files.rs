//! The text files of a Lisp routine: `file.find`, `file.read`, `file.open`, `file.write` and
//! `file.close`.
//!
//! A file is read and written through the folders of the session. What a routine writes is kept here and
//! replaces the file in one step when the routine closes it, or ends. A file is not part of the drawing,
//! so undo does not take it back. A routine cannot write a routine file: routines that change others are
//! how unwanted ones spread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arc_base::{Error, Result};
use arc_command::error::codes::{PATH_NOT_FOUND, PERMISSION_DENIED};
use arc_command::{Permission, Session};
use serde_json::{Value, json};

use super::{protocol, text_of};
use crate::error::codes;
use crate::save::{check_target_writable, write_atomic};
use crate::script;

/// The most bytes that the open files of a routine hold (64 MiB).
const MAX_BYTES: usize = 64 * 1024 * 1024;

/// The most files that are open for writing at a time.
const MAX_FILES: usize = 256;

/// The byte order mark, which some programs need to read a file as UTF-8.
const MARK: &str = "\u{feff}";

/// A file that is open for writing.
struct Open {
    path: PathBuf,
    bytes: Vec<u8>,
    /// Whether the text before is in the code page of older programs, so that the new text is too.
    legacy: bool,
}

/// The files that the routine writes, by number.
#[derive(Default)]
pub(super) struct Files {
    open: BTreeMap<u64, Open>,
    last: u64,
}

fn allowed(session: &Session, permission: Permission, name: &str) -> Result<()> {
    if session.permissions.contains(&permission) {
        return Ok(());
    }
    Err(Error::new(PERMISSION_DENIED).with_detail("permission", name))
}

/// `None` instead of the error of a file, or a folder, that does not exist.
fn existing<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == PATH_NOT_FOUND.code => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether `path` names a routine file; a file system may ignore dots and spaces at the end of a name.
fn names_routine(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    script::is_routine(Path::new(name.trim_end_matches(['.', ' '])))
}

impl Files {
    /// The answer to a request about files; `None` when `method` is another one. `at` gives the path of a
    /// file name.
    pub(super) fn answer(
        &mut self,
        session: &Session,
        at: impl Fn(&str) -> PathBuf,
        method: &str,
        params: &Value,
    ) -> Result<Option<Value>> {
        Ok(Some(match method {
            "file.find" => {
                allowed(session, Permission::FileRead, "file_read")?;
                let path = at(text_of(params, "path")?);
                // A file that may not be read is not found either.
                let found = session.roots.open_read(&path).is_ok();
                json!(found.then(|| path.to_string_lossy()))
            }
            "file.read" => {
                allowed(session, Permission::FileRead, "file_read")?;
                let path = at(text_of(params, "path")?);
                let bytes = existing(script::read_bytes(&session.roots, &path))?;
                json!(bytes.map(|bytes| {
                    let text = script::text_or_legacy(bytes);
                    text.strip_prefix(MARK).map_or(text.clone(), str::to_owned)
                }))
            }
            "file.open" => {
                allowed(session, Permission::FileWrite, "file_write")?;
                let path = at(text_of(params, "path")?);
                json!(self.start(session, path, params)?)
            }
            "file.write" => {
                self.write(params["file"].as_u64(), text_of(params, "text")?)?;
                Value::Null
            }
            "file.close" => {
                let number = params["file"].as_u64().ok_or_else(protocol)?;
                let file = self.open.remove(&number).ok_or_else(closed)?;
                write_atomic(session, &file.path, &file.bytes)?;
                Value::Null
            }
            _ => return Ok(None),
        }))
    }

    /// Opens a file for writing; `None` when its folder does not exist.
    fn start(&mut self, session: &Session, path: PathBuf, params: &Value) -> Result<Option<u64>> {
        if names_routine(&path) {
            return Err(Error::new(codes::ROUTINE_FILE));
        }
        if self.open.len() >= MAX_FILES {
            return Err(script::limit("routine_files", MAX_FILES));
        }
        if existing(check_target_writable(session, &path))?.is_none() {
            return Ok(None);
        }
        let before = if params["append"] == true {
            existing(script::read_bytes(&session.roots, &path))?
        } else {
            None
        };
        let bytes = match before {
            Some(bytes) => bytes,
            None if params["mark"] == true => MARK.as_bytes().to_vec(),
            None => Vec::new(),
        };
        self.last += 1;
        let legacy = std::str::from_utf8(&bytes).is_err();
        self.open.insert(
            self.last,
            Open {
                path,
                bytes,
                legacy,
            },
        );
        Ok(Some(self.last))
    }

    fn write(&mut self, number: Option<u64>, text: &str) -> Result<()> {
        let held: usize = self.open.values().map(|file| file.bytes.len()).sum();
        if held.saturating_add(text.len()) > MAX_BYTES {
            return Err(script::limit("routine_file_bytes", MAX_BYTES));
        }
        let file = number.and_then(|n| self.open.get_mut(&n));
        let file = file.ok_or_else(closed)?;
        if file.legacy {
            // The encoder is that of a DXF file, which spells control characters out.
            for part in text.split_inclusive(|c: char| c.is_ascii_control()) {
                let line = part.trim_end_matches(|c: char| c.is_ascii_control());
                let encoded = arc_io_dxf::encoding::encode_legacy(line, script::LEGACY_CODE_PAGE);
                file.bytes.extend(encoded);
                file.bytes.extend_from_slice(&part.as_bytes()[line.len()..]);
            }
        } else {
            file.bytes.extend_from_slice(text.as_bytes());
        }
        Ok(())
    }

    /// Writes the files that the routine left open. Returns the first error.
    pub(super) fn close_all(&mut self, session: &Session) -> Result<()> {
        let open = std::mem::take(&mut self.open);
        let written = open
            .into_values()
            .map(|file| write_atomic(session, &file.path, &file.bytes).map(|_| ()));
        // Every file is written, also after one that cannot be.
        written.fold(Ok(()), Result::and)
    }
}

/// The error of a file that a routine used after the run that opened it.
fn closed() -> Error {
    Error::new(arc_command::error::codes::PATH_IO).with_detail("reason", "closed")
}
