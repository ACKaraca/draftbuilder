//! The drawings that a drawing references, and where its images are: finds and reads their files and keeps them for display.
//!
//! A snapshot holds link objects with paths and no content. [`of`] gives the loaded drawings for the links of
//! a snapshot and reads them the first time they are asked for. What is loaded belongs to the values of the
//! link objects, so an undo shows the earlier state again, and a reload is a change of the link object.
//!
//! A path is looked up as it is, from the folder of the drawing that has it, and by its file name in that
//! folder. A file is read through the roots of the session that opened the drawing or attached the
//! reference. The window opens a drawing for a person, so its references may be in any local folder; a path
//! to another machine is never followed.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::File;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use arc_base::id::Identifier;
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{Permission, Roots, Session};
use arc_doc::link::{self, LINK_TYPE, LinkInfo, LinkState, Links, Opened};
use arc_doc::{Snapshot, Value};
use arc_draft::image::{IMAGE, field};
use arc_io_dxf::Drawing;
use arc_io_dxf::{EntityKind, ObjectKind, Value as DxfValue};

use crate::block::prepare;
use crate::error::codes;
use crate::open::{detect, open_output, read_drawing};
use crate::scratch::scratch;

/// The most states of links kept loaded, and the most files.
const MAX_LOADED: usize = 16;
const MAX_FILES: usize = 256;

/// Where a link was made: what its path is relative to and who may read it.
#[derive(Debug, Clone)]
pub(crate) struct Home {
    /// The file of the drawing that has the link; `None` for one attached to an open drawing, whose path is
    /// absolute.
    file: Option<PathBuf>,
    session: Session,
    /// Whether the file may be in any local folder.
    anywhere: bool,
}

/// The time and the size of a file: another one means that it was written again.
pub(crate) type Stamp = (Option<SystemTime>, u64);
/// The values of the links of a snapshot.
type Values = Vec<(ObjectId, Vec<Option<Value>>)>;

/// The drawings loaded for the values of links, and where they are.
struct Loaded {
    of: Values,
    links: Links,
    drawings: Vec<Home>,
}

#[derive(Default)]
struct State {
    homes: BTreeMap<ObjectId, Home>,
    files: BTreeMap<PathBuf, (Stamp, Snapshot)>,
    /// The identifier each file has as a document of this process.
    documents: BTreeMap<PathBuf, ObjectId>,
    /// The image files that were attached to each drawing, by its model space, as the paths in the drawing.
    images: BTreeMap<ObjectId, BTreeSet<String>>,
    loaded: VecDeque<Loaded>,
}

static STATE: Mutex<State> = Mutex::new(State {
    homes: BTreeMap::new(),
    files: BTreeMap::new(),
    documents: BTreeMap::new(),
    images: BTreeMap::new(),
    loaded: VecDeque::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The link objects of `snapshot`.
pub(crate) fn all(snapshot: &Snapshot) -> Vec<ObjectId> {
    let links = snapshot.iter_type(LINK_TYPE).into_iter().flatten();
    links.map(|(_, object)| object.id).collect()
}

/// The objects of `snapshot` that need a home: its links, and its model space, which stands for its images.
pub(crate) fn homed(snapshot: &Snapshot) -> Vec<ObjectId> {
    let mut out = all(snapshot);
    out.extend(crate::model_space(snapshot));
    out
}

/// The loaded drawings for the links of `snapshot`; `None` when it has no link.
#[must_use]
pub fn of(snapshot: &Snapshot) -> Option<Links> {
    loaded(snapshot, |loaded| loaded.links.clone())
}

fn loaded<T>(snapshot: &Snapshot, read: impl FnOnce(&Loaded) -> T) -> Option<T> {
    let links = snapshot.iter_type(LINK_TYPE).ok()?;
    let links: Values = links.map(|(_, o)| (o.id, o.values.clone())).collect();
    if links.is_empty() {
        return None;
    }
    let mut state = state();
    if let Some(found) = state.loaded.iter().find(|loaded| loaded.of == links) {
        return Some(read(found));
    }
    let (made, drawings) = state.load(snapshot);
    let made = Loaded {
        of: links,
        links: made,
        drawings,
    };
    if state.loaded.len() >= MAX_LOADED {
        state.loaded.pop_front();
    }
    let out = read(&made);
    state.loaded.push_back(made);
    Some(out)
}

/// Says that `links` come from the drawing in `file`, or were attached when that is `None`, in `session`.
/// With `anywhere` their files may be in any local folder.
pub(crate) fn home(links: &[ObjectId], file: Option<&Path>, session: &Session, anywhere: bool) {
    let home = Home {
        file: file.map(Path::to_path_buf),
        session: session.clone(),
        anywhere,
    };
    let mut state = state();
    // The files are looked for anew.
    let concerned = |loaded: &Loaded| loaded.of.iter().any(|(id, _)| links.contains(id));
    state.loaded.retain(|entry| !concerned(entry));
    state
        .homes
        .extend(links.iter().map(|id| (*id, home.clone())));
}

/// Whether it is known who may read the file of `link`; not after a package was opened.
pub(crate) fn has_home(link: ObjectId) -> bool {
    state().homes.contains_key(&link)
}

/// Lets `copy` stand for the link `source` of another drawing: it is read as that one. Returns the path of the
/// copy, which does not depend on the folder of the other drawing.
pub(crate) fn carry(source: ObjectId, path: &str, copy: ObjectId) -> String {
    let mut state = state();
    let Some(home) = state.homes.get(&source).cloned() else {
        return path.to_owned();
    };
    let found = locate(home.file.as_deref(), path);
    let home = match found {
        Some(_) => Home { file: None, ..home },
        None => home,
    };
    state.homes.insert(copy, home);
    found.map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// The places a file with the path `path` may be at, for a drawing in `file`; none for a path to another
/// machine or to a device.
fn places(file: Option<&Path>, path: &str) -> Vec<PathBuf> {
    let path = path.trim();
    if path.is_empty() || path.starts_with("\\\\") || path.starts_with("//") {
        return Vec::new();
    }
    let native = PathBuf::from(path.replace(['\\', '/'], MAIN_SEPARATOR_STR));
    let Some(folder) = file.and_then(Path::parent) else {
        return Vec::from_iter(native.is_absolute().then_some(native));
    };
    // The name also for a path of another system, which is not a path here.
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    vec![folder.join(&native), folder.join(name)]
}

/// The file with the path `path` for a drawing in `file`, when there is one.
fn locate(file: Option<&Path>, path: &str) -> Option<PathBuf> {
    places(file, path).into_iter().find(|p| p.is_file())
}

fn not_found() -> Error {
    Error::new(arc_command::error::codes::PATH_NOT_FOUND)
}

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

impl Home {
    /// The session that reads the file at `path`.
    fn reader(&self, path: &Path) -> Result<Session> {
        let mut session = self.session.clone();
        if self.anywhere {
            session.permissions.insert(Permission::FileRead);
            session.roots = Roots::new(path.parent(), None)?;
        }
        Ok(session)
    }
}

/// Where images are looked for.
#[derive(Debug)]
pub(crate) enum Place {
    /// An open drawing, by its model space: its folder and the files that were attached to it.
    Open(ObjectId),
    /// A drawing that is shown as a reference.
    Referenced(Box<Home>),
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Open(a), Self::Open(b)) => a == b,
            (Self::Referenced(a), Self::Referenced(b)) => {
                a.file == b.file && a.anywhere == b.anywhere
            }
            _ => false,
        }
    }
}

impl Place {
    /// The image file with the path `path` and what it is called on this computer.
    pub(crate) fn open(&self, path: &str) -> Result<(PathBuf, File)> {
        let canonical = |found: &Path| {
            std::fs::canonicalize(found)
                .map_err(|e| Error::new(arc_command::error::codes::PATH_IO).with_source(e))
        };
        let home = match self {
            Self::Referenced(home) => Some((**home).clone()),
            Self::Open(space) => {
                let state = state();
                let attached = state.images.get(space).is_some_and(|i| i.contains(path));
                if attached && let Some(found) = locate(None, path) {
                    drop(state);
                    let file = File::open(&found).map_err(|e| {
                        Error::new(arc_command::error::codes::PATH_IO).with_source(e)
                    })?;
                    return Ok((canonical(&found)?, file));
                }
                state.homes.get(space).cloned()
            }
        };
        let home = home.ok_or_else(not_found)?;
        let found = locate(home.file.as_deref(), path).ok_or_else(not_found)?;
        let session = home.reader(&found)?;
        if !session.permissions.contains(&Permission::FileRead) {
            return Err(Error::new(arc_command::error::codes::PERMISSION_DENIED));
        }
        let file = session.roots.open_read(&found)?;
        Ok((canonical(&found)?, file))
    }
}

/// Where the images of `snapshot` and of the drawings it references are; `None` without a model space.
pub(crate) fn places_of(snapshot: &Snapshot) -> Option<Vec<Place>> {
    let own = Place::Open(crate::model_space(snapshot)?);
    let drawings = loaded(snapshot, |loaded| loaded.drawings.clone());
    let drawings = drawings.unwrap_or_default().into_iter();
    let referenced = drawings.map(|home| Place::Referenced(Box::new(home)));
    Some(std::iter::once(own).chain(referenced).collect())
}

/// Lets the drawing with the model space `space` read the image at `path`, which its caller could read.
pub(crate) fn allow(space: ObjectId, path: &str) {
    state()
        .images
        .entry(space)
        .or_default()
        .insert(path.to_owned());
}

/// The path for an image that goes from the drawing with the model space `from` to the one with `to`: an
/// absolute one when the file is found, which the other drawing may then read too.
pub(crate) fn carry_image(from: ObjectId, path: &str, to: ObjectId) -> String {
    if Place::Open(from).open(path).is_err() {
        return path.to_owned();
    }
    let (file, attached) = image_home(&state(), from, path);
    let found = locate(file.as_deref().filter(|_| !attached), path);
    let path = found.map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned());
    allow(to, &path);
    path
}

/// The file of the drawing with the model space `space`, and whether the image at `path` was attached to it.
fn image_home(state: &State, space: ObjectId, path: &str) -> (Option<PathBuf>, bool) {
    let attached = state.images.get(&space).is_some_and(|i| i.contains(path));
    let file = state.homes.get(&space).and_then(|home| home.file.clone());
    (file, attached)
}

/// The model space of the drawing at `path` as a drawing of its own, with the insertion base point at the
/// origin. With `block` it is the content of a block with the name instead.
pub(crate) fn read(session: &Session, path: &Path, block: Option<&str>) -> Result<Snapshot> {
    let file = path.to_owned();
    let block = block.map(str::to_owned);
    let (snapshot, ()) = scratch(session, move |ctx| {
        let format = detect(ctx, &file)?;
        let mut output = read_drawing(ctx, &file, format)?;
        prepare(&mut output.drawing, block.as_deref())?;
        open_output(ctx, output, format, None).map(drop)
    })?;
    Ok(snapshot)
}

/// Reads the drawing that `link` of `snapshot` names as the content of a block with the name `block`.
///
/// # Errors
///
/// `cmd.path.not_found`, and the errors of the reading.
pub(crate) fn read_block(snapshot: &Snapshot, link: ObjectId, block: &str) -> Result<Snapshot> {
    let info = link::info(snapshot, link).ok_or_else(not_found)?;
    let home = state().homes.get(&link).cloned().ok_or_else(not_found)?;
    let path = locate(home.file.as_deref(), &info.path).ok_or_else(not_found)?;
    let copy = read(&home.reader(&path)?, &path, Some(block))?;
    self::home(&all(&copy), Some(&path), &home.session, home.anywhere);
    Ok(copy)
}

impl State {
    fn document(&mut self, path: &Path) -> ObjectId {
        let next = self.documents.len() as u128 + 1;
        *self
            .documents
            .entry(path.to_owned())
            .or_insert_with(|| ObjectId::from_u128(next))
    }

    /// Opens the file at `path`, or takes it from memory when it was not written since.
    fn open(&mut self, home: &Home, path: &Path) -> Result<Opened> {
        let session = home.reader(path)?;
        // Another session may have read the file.
        if !session.permissions.contains(&Permission::FileRead) {
            return Err(Error::new(arc_command::error::codes::PERMISSION_DENIED));
        }
        drop(session.roots.open_read(path)?);
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| Error::new(arc_command::error::codes::PATH_IO).with_source(e))?;
        let now = stamp(&canonical).unwrap_or_default();
        let kept = self.files.get(&canonical).filter(|(at, _)| *at == now);
        let snapshot = if let Some((_, snapshot)) = kept {
            snapshot.clone()
        } else {
            let snapshot = read(&session, path, None)?;
            if self.files.len() >= MAX_FILES {
                self.files.clear();
            }
            self.files
                .insert(canonical.clone(), (now, snapshot.clone()));
            snapshot
        };
        Ok(Opened {
            location: path.to_string_lossy().into_owned(),
            document: self.document(&canonical),
            // Links record no content: a file is read again when a person asks for it.
            content: [0; 32],
            snapshot,
        })
    }

    fn load(&mut self, snapshot: &Snapshot) -> (Links, Vec<Home>) {
        let mut roots = BTreeMap::new();
        for id in all(snapshot) {
            if let (Some(info), Some(home)) = (link::info(snapshot, id), self.homes.get(&id)) {
                roots.insert(info.path, home.clone());
            }
        }
        let file = roots.values().find_map(|home| home.file.clone());
        let itself = file.as_deref().map(std::fs::canonicalize);
        let document = self.document(&itself.and_then(std::result::Result::ok).unwrap_or_default());
        // The home of the links in each drawing that is loaded.
        let nested: RefCell<BTreeMap<String, Home>> = RefCell::default();
        let state = RefCell::new(self);
        let resolver = |from: &str, path: &str| {
            let home = match nested.borrow().get(from) {
                Some(home) => home.clone(),
                None => roots.get(path).cloned().ok_or_else(not_found)?,
            };
            let found = locate(home.file.as_deref(), path).ok_or_else(not_found)?;
            let opened = state.borrow_mut().open(&home, &found)?;
            let home = Home {
                file: Some(found),
                ..home
            };
            nested.borrow_mut().insert(opened.location.clone(), home);
            Ok(opened)
        };
        let links = link::load(snapshot, document, "", &resolver, &Limits::DEFAULT);
        (links, nested.take().into_values().collect())
    }
}

/// The state of a reference, as a list shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The drawing is shown.
    Loaded,
    /// The file was written again after it was read.
    Changed,
    /// The reference is kept and not shown.
    Unloaded,
    /// No file is at the path.
    NotFound,
    /// The file is there and cannot be read, or not by this session.
    Unreadable,
}

/// The file that `link` was found at and its state.
pub(crate) fn status(
    snapshot: &Snapshot,
    link: ObjectId,
    info: &LinkInfo,
) -> (Option<PathBuf>, Status) {
    let loaded = of(snapshot).and_then(|links| links.state(link).cloned());
    let state = state();
    let home = state.homes.get(&link);
    let found = locate(home.and_then(|h| h.file.as_deref()), &info.path);
    let status = match (&loaded, &found) {
        (Some(LinkState::NotLoaded), _) => Status::Unloaded,
        (_, None) => Status::NotFound,
        (Some(LinkState::Resolved(_) | LinkState::Outdated(_)), Some(path)) => {
            let read = std::fs::canonicalize(path)
                .ok()
                .and_then(|p| state.files.get(&p).map(|(at, _)| *at));
            if read.is_some() && read != stamp(path) {
                Status::Changed
            } else {
                Status::Loaded
            }
        }
        _ => Status::Unreadable,
    };
    (found, status)
}

/// Opens the file at `path` for `session`, to know that it can be read before a link names it.
///
/// # Errors
///
/// `cmd.path.not_found`, and the errors of the reading.
pub(crate) fn check(session: &Session, path: &str) -> Result<()> {
    let home = Home {
        file: None,
        session: session.clone(),
        anywhere: false,
    };
    let found = locate(None, path).ok_or_else(not_found)?;
    state().open(&home, &found).map(drop)
}

/// `to` from the folder `from`, when it is in it or beside it.
pub(crate) fn relative(from: &Path, to: &Path) -> Option<String> {
    let below = |folder: &Path| Some(to.strip_prefix(folder).ok()?.to_str()?.to_owned());
    let path = match below(from) {
        Some(path) => path,
        None => format!("..{MAIN_SEPARATOR_STR}{}", below(from.parent()?)?),
    };
    Some(path.replace('/', "\\"))
}

/// The path in a file in `folder` for the file that a drawing in `file` names `path`. `None` when the path
/// stays: it came with a drawing that stays in its folder.
fn new_path(file: Option<&Path>, path: &str, folder: &Path) -> Option<String> {
    if file.and_then(Path::parent) == Some(folder) {
        return None;
    }
    let absolute = places(file, path).into_iter().next();
    let found = locate(file, path).or(absolute)?;
    let whole = || found.to_string_lossy().into_owned();
    Some(relative(folder, &found).unwrap_or_else(whole))
}

/// Gives the external references and images of `drawing`, an export of `snapshot`, the paths that hold for
/// the file `target`. A path that came with the drawing stays while the drawing stays in its folder. An
/// attached file in the folder of the drawing or beside it gets a relative path, so a project can move as a
/// whole.
pub(crate) fn write_paths(snapshot: &Snapshot, drawing: &mut Drawing, target: &Path) {
    let Ok(target) = std::path::absolute(target) else {
        return;
    };
    let Some(folder) = target.parent() else {
        return;
    };
    let state = state();
    let mut paths = BTreeMap::new();
    for id in all(snapshot) {
        if let (Some(info), Some(home)) = (link::info(snapshot, id), state.homes.get(&id))
            && let Some(new) = new_path(home.file.as_deref(), &info.path, folder)
        {
            paths.insert(info.path, new);
        }
    }
    for block in &mut drawing.blocks {
        if let EntityKind::Block(begin) = &mut block.begin.kind
            && let Some(path) = &mut begin.xref_path
            && let Some(new) = paths.get(path)
        {
            path.clone_from(new);
        }
    }
    let Some(space) = crate::model_space(snapshot) else {
        return;
    };
    let images = snapshot.iter_type(IMAGE).into_iter().flatten();
    let images = images.filter_map(|(_, o)| match o.values.get(field::PATH) {
        Some(Some(Value::String(path))) => Some(path.as_str()),
        _ => None,
    });
    let images: BTreeSet<&str> = images.collect();
    let new = |path: &&str| {
        let (file, attached) = image_home(&state, space, path);
        if file.is_none() && !attached {
            return None;
        }
        new_path(file.as_deref().filter(|_| !attached), path, folder)
    };
    let images: BTreeMap<&str, String> = images
        .into_iter()
        .filter_map(|path| Some((path, new(&path)?)))
        .collect();
    for object in &mut drawing.objects {
        if let ObjectKind::Preserved(record) = &mut object.kind
            && record.kind == "IMAGEDEF"
        {
            for group in &mut record.groups {
                if let (1, DxfValue::Text(path)) = (group.code, &mut group.value)
                    && let Some(new) = images.get(path.as_str())
                {
                    path.clone_from(new);
                }
            }
        }
    }
}

/// The error of a command that names a reference the drawing does not have.
pub(crate) fn unknown(name: &str) -> Error {
    Error::new(codes::XREF_UNKNOWN).with_detail("name", name)
}
