//! The files of the images of a drawing: finds, reads and keeps them for the window and the plot.
//!
//! An image is looked up like the drawing of an external reference (see [`crate::links`]), with the rights
//! of the session that opened the drawing. An image that a person or a program attached is read again from
//! where it was, because its session could read that file.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use arc_base::bitmap::Bitmap;
use arc_base::{Error, ObjectId, Result};
use arc_command::Session;
use arc_doc::Snapshot;
use arc_draft::image::{ImageSource, Images};
use image::{ImageReader, Limits};

use crate::error::codes;
use crate::links::{self, Stamp};

/// The most pixels of an image, and the most memory of the images kept.
const MAX_PIXELS: u64 = 100_000_000;
const MAX_KEPT_BYTES: usize = 1 << 30;
/// The most sources kept, one for each open drawing with the drawings it references.
const MAX_SOURCES: usize = 64;

/// A file as it was at a time; without pixels when it is no image.
type Kept = (Stamp, Option<Arc<Bitmap>>);

#[derive(Default)]
struct State {
    files: BTreeMap<PathBuf, Kept>,
    sources: VecDeque<Arc<Source>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    files: BTreeMap::new(),
    sources: VecDeque::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The images of a drawing and of the drawings it references.
// shortcut: a path is tried from each drawing in turn, so two images with the same relative path in two
// folders show the first; look up by drawing when `ImageSource` knows which one asks.
#[derive(Debug, PartialEq)]
struct Source(Vec<links::Place>);

impl ImageSource for Source {
    fn image(&self, path: &str) -> Option<Arc<Bitmap>> {
        let mut found = self.0.iter().filter_map(|place| place.open(path).ok());
        found.find_map(|(path, file)| read(&path, file).ok())
    }
}

/// Where the pixels of the images of `snapshot` come from; the same source for the same drawing.
#[must_use]
pub fn of(snapshot: &Snapshot) -> Option<Images> {
    let source = Source(links::places_of(snapshot)?);
    let mut state = state();
    if let Some(known) = state.sources.iter().find(|s| ***s == source) {
        return Some(Images(known.clone()));
    }
    if state.sources.len() >= MAX_SOURCES {
        state.sources.pop_front();
    }
    let made = Arc::new(source);
    state.sources.push_back(made.clone());
    Some(Images(made))
}

fn unreadable() -> Error {
    Error::new(codes::IMAGE_UNREADABLE)
}

fn decode(file: File) -> Option<Bitmap> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(arc_draft::image::MAX_PIXEL_SIDE);
    limits.max_image_height = Some(arc_draft::image::MAX_PIXEL_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 8);
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let image = reader.decode().ok()?;
    if u64::from(image.width()) * u64::from(image.height()) > MAX_PIXELS {
        return None;
    }
    let rgba = image.into_rgba8();
    Bitmap::new(rgba.width(), rgba.height(), rgba.into_raw())
}

/// The pixels of the open `file` at `path`, from memory when it was not written since.
fn read(path: &Path, file: File) -> Result<Arc<Bitmap>> {
    let now = links::stamp(path).unwrap_or_default();
    let mut state = state();
    if let Some((_, kept)) = state.files.get(path).filter(|(at, _)| *at == now) {
        return kept.clone().ok_or_else(unreadable);
    }
    let pixels = decode(file).map(Arc::new);
    let bytes = |kept: &Kept| kept.1.as_ref().map_or(0, |p| p.rgba().len());
    state.files.remove(path);
    if state.files.values().map(bytes).sum::<usize>() > MAX_KEPT_BYTES {
        // What is drawn now is held elsewhere as well.
        state.files.clear();
    }
    state.files.insert(path.to_owned(), (now, pixels.clone()));
    pixels.ok_or_else(unreadable)
}

/// The size in pixels of the image at `path`, which `session` may read. The drawing with the model space
/// `space` may show it from now on.
///
/// # Errors
///
/// The errors of the path, and `db.cmd.image_unreadable` for a file that is no image.
pub(super) fn admit(session: &Session, space: ObjectId, path: &str) -> Result<[u32; 2]> {
    let file = session.roots.open_read(Path::new(path))?;
    let canonical = std::fs::canonicalize(path)
        .map_err(|e| Error::new(arc_command::error::codes::PATH_IO).with_source(e))?;
    let pixels = read(&canonical, file)?;
    links::allow(space, path);
    Ok([pixels.width(), pixels.height()])
}
