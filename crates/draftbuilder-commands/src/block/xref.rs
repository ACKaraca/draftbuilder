//! External references: XATTACH (`draftbuilder.xref.attach`) shows another drawing in this one, and XREF
//! (`draftbuilder.xref.manage`) lists, reloads, unloads, detaches and binds the references and gives them
//! another path. Reading the files is in [`crate::links`].

use arc_base::{Error, ObjectId, Result};
use arc_command::{
    Accept, CommandSpec, Context, Permission, Prompt, PromptInput, PromptState, Step,
};
use arc_doc::link::{self, LINK_TYPE, LinkInfo, LinkSpec, LoadMode};
use arc_doc::{FieldPath, Header, Snapshot, Value};
use arc_draft::types::{BLOCK, BLOCK_REF, EXTERNAL_REF, entity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::attribute::{attributes_of, defaults};
use super::file::name_of_file;
use super::insert::{Placed, placement, references};
use crate::draw::create::{Created, accept_all, done, keyword_of, machine, option};
use crate::draw::spec;
use crate::error::{Message, codes};
use crate::links::{self, Status, status, unknown};
use crate::modify::erase_entities;
use crate::text::style::check_name;
use crate::text::{invalid, style_named, text};
use crate::transplant::transplant_block;

/// The identifier of the command XATTACH runs.
pub const ATTACH: &str = "draftbuilder.xref.attach";
/// The identifier of the command XREF runs.
pub const MANAGE: &str = "draftbuilder.xref.manage";

/// Parameters of `draftbuilder.xref.attach`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachParams {
    /// The absolute path of the DWG or DXF file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The name of the reference; the name of the file without its extension when absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 255))]
    pub name: Option<String>,
    /// Whether a drawing that references this one leaves the reference out.
    #[serde(default)]
    pub overlay: bool,
    /// The insertion points in drawing units, one placement each.
    #[schemars(length(min = 1, max = 10000))]
    pub points: Vec<[f64; 2]>,
    /// The scale along the axes, not zero; a negative one mirrors. 1 when absent.
    #[serde(default)]
    pub scale: Option<[f64; 2]>,
    /// The rotation in radians; 0 when absent.
    #[serde(default)]
    pub rotation: Option<f64>,
}

/// What `draftbuilder.xref.manage` does with the references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Only lists them.
    List,
    /// Reads the files again and shows the references.
    Reload,
    /// Keeps the references and does not show them.
    Unload,
    /// Removes the references and their placements.
    Detach,
    /// Makes blocks of the references: the drawing no longer needs the files.
    Bind,
    /// Gives one reference the path `path`.
    Path,
}

/// Parameters of `draftbuilder.xref.manage`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageParams {
    /// What to do.
    pub action: Action,
    /// The names of the references; all of them when absent.
    #[serde(default)]
    #[schemars(length(min = 1, max = 10000))]
    pub names: Option<Vec<String>>,
    /// The absolute path of the file for the action `path`, inside the session's read roots.
    #[serde(default)]
    #[schemars(length(min = 1, max = 4095))]
    pub path: Option<String>,
}

/// One external reference.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Reference {
    /// The name.
    pub name: String,
    /// The path as it is stored.
    pub path: String,
    /// The file it was found at.
    pub found: Option<String>,
    /// The state.
    pub status: Status,
    /// Whether it is an overlay.
    pub overlay: bool,
    /// The number of its placements.
    pub placements: usize,
}

/// The result of `draftbuilder.xref.manage`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ManageResult {
    /// The references of the drawing after the command, by name.
    pub references: Vec<Reference>,
    /// The names of layers, styles and blocks that differ in a bound file and the drawing; the blocks use
    /// those of the drawing.
    pub kept: Vec<String>,
}

const ATTACH_LABEL: Message = Message {
    message_id: "db-cmd-xref-attach-label",
};
const ATTACH_DESCRIPTION: Message = Message {
    message_id: "db-cmd-xref-attach-description",
};
const MANAGE_LABEL: Message = Message {
    message_id: "db-cmd-xref-manage-label",
};
const MANAGE_DESCRIPTION: Message = Message {
    message_id: "db-cmd-xref-manage-description",
};
const PATH: Message = Message {
    message_id: "db-cmd-xref-path",
};
const NAME: Message = Message {
    message_id: "db-cmd-xref-name",
};
const ACTION: Message = Message {
    message_id: "db-cmd-xref-action",
};
const OPTION_OVERLAY: Message = Message {
    message_id: "db-cmd-xref-option-overlay",
};
const OPTION_LIST: Message = Message {
    message_id: "db-cmd-xref-option-list",
};
const OPTION_RELOAD: Message = Message {
    message_id: "db-cmd-xref-option-reload",
};
const OPTION_UNLOAD: Message = Message {
    message_id: "db-cmd-xref-option-unload",
};
const OPTION_DETACH: Message = Message {
    message_id: "db-cmd-xref-option-detach",
};
const OPTION_BIND: Message = Message {
    message_id: "db-cmd-xref-option-bind",
};
const OPTION_PATH: Message = Message {
    message_id: "db-cmd-xref-option-path",
};

/// The name a reference has in the drawing: its own, or that of its file.
fn name_of(info: &LinkInfo) -> String {
    let file = || {
        let name = info.path.rsplit(['/', '\\']).next().unwrap_or_default();
        name_of_file(name)
    };
    info.name.clone().unwrap_or_else(file)
}

/// The references of the drawing, by name.
fn all(snapshot: &Snapshot) -> Vec<(ObjectId, LinkInfo)> {
    let links = links::all(snapshot).into_iter();
    let mut out: Vec<_> = links
        .filter_map(|id| Some((id, link::info(snapshot, id)?)))
        .collect();
    out.sort_by_cached_key(|(id, info)| (crate::fold::fold(&name_of(info)), *id));
    out
}

/// The placements of the reference `link`.
fn placements(snapshot: &Snapshot, link: ObjectId) -> Vec<ObjectId> {
    snapshot.referrers(link).map(|r| r.source).collect()
}

fn taken(snapshot: &Snapshot, name: &str) -> bool {
    [BLOCK, LINK_TYPE]
        .iter()
        .any(|key| style_named(snapshot, key, name).is_some())
}

fn attach(ctx: &mut Context<'_>, p: AttachParams) -> Result<Created> {
    links::check(ctx.session(), &p.path)?;
    let snapshot = ctx.snapshot().clone();
    let same = |(_, info): &&(ObjectId, LinkInfo)| {
        info.path == p.path
            && info.overlay == p.overlay
            && p.name.as_ref().is_none_or(|n| *n == name_of(info))
    };
    let link = if let Some((link, _)) = all(&snapshot).iter().find(same) {
        *link
    } else {
        let name = p.name.unwrap_or_else(|| name_of_file(&p.path));
        check_name(&name)?;
        if taken(&snapshot, &name) {
            return Err(Error::new(codes::XREF_NAME_TAKEN).with_detail("name", name));
        }
        let link: ObjectId = ctx.new_id();
        let made = LinkSpec {
            document: link::any_document(),
            path: &p.path,
            hub_resource: None,
            mode: LoadMode::Full,
        };
        let txn = ctx.txn()?;
        link::create(txn, link, &made)?;
        txn.modify(link, FieldPath::new(link::NAME), Some(Value::String(name)))?;
        txn.modify(
            link,
            FieldPath::new(link::OVERLAY),
            Some(Value::Bool(p.overlay)),
        )?;
        links::home(&[link], None, ctx.session(), false);
        link
    };
    let placed = Placed {
        points: &p.points,
        scale: p.scale,
        rotation: p.rotation,
    };
    references(ctx, &snapshot, EXTERNAL_REF, link, &placed, None)
}

/// Marks the link as read again. The number makes it another state, which is loaded anew.
fn reload(ctx: &mut Context<'_>, link: ObjectId) -> Result<()> {
    let txn = ctx.txn()?;
    let object = txn.snapshot().get(txn.snapshot().resolve(link)?)?;
    let schema = txn.snapshot().registry().get(LINK_TYPE).map(|t| &t.schema);
    let at = schema.and_then(|s| s.fields.iter().position(|f| f.name == "revision"));
    let last = match at.and_then(|at| object.values.get(at)) {
        Some(Some(Value::I64(last))) => *last,
        _ => 0,
    };
    let full = Value::String("full".to_owned());
    txn.modify(link, FieldPath::new("load_mode"), Some(full))?;
    let next = Value::I64(last.wrapping_add(1));
    txn.modify(link, FieldPath::new("revision"), Some(next))
}

fn detach(ctx: &mut Context<'_>, link: ObjectId) -> Result<()> {
    let placed = placements(ctx.snapshot(), link);
    erase_entities(ctx, &placed)?;
    ctx.txn()?.delete(link)
}

/// Makes a block of the drawing `link` names and block references of its placements.
fn bind(ctx: &mut Context<'_>, link: ObjectId, name: &str, kept: &mut Vec<String>) -> Result<()> {
    let snapshot = ctx.txn()?.snapshot().clone();
    let mut free = name.to_owned();
    let mut n = 1_u32;
    while style_named(&snapshot, BLOCK, &free).is_some() {
        n = n.saturating_add(1);
        free = format!("{name} ({n})");
    }
    let source = links::read_block(&snapshot, link, &free)?;
    let block = super::block_named(&source, &free)?;
    let attributes = defaults(&attributes_of(&source, block)?);
    let made = transplant_block(ctx, &source, block, None)?;
    kept.extend(made.kept);
    let block = made.ids.first().copied().ok_or_else(|| unknown(name))?;
    for id in placements(&snapshot, link) {
        let object = snapshot.get(snapshot.resolve(id)?)?;
        let mut values = object.values.clone();
        // The fields up to the rotation are those of a block reference.
        values.truncate(entity::REF_ATTRIBUTES);
        if let Some(kind) = values.get_mut(entity::KIND) {
            *kind = Some(Value::Reference(block));
        }
        values.push(Some(Value::Map(attributes.clone())));
        let header = Header {
            owner: object.header.owner,
            ..Header::default()
        };
        let new: ObjectId = ctx.new_id();
        ctx.txn()?.create(BLOCK_REF, new, header, values)?;
    }
    detach(ctx, link)
}

fn change(ctx: &mut Context<'_>, p: &ManageParams, kept: &mut Vec<String>) -> Result<()> {
    let snapshot = ctx.snapshot().clone();
    let mut chosen = all(&snapshot);
    if let Some(names) = &p.names {
        let is = |info: &LinkInfo, name: &str| {
            crate::fold::fold(&name_of(info)) == crate::fold::fold(name)
        };
        for name in names {
            if !chosen.iter().any(|(_, info)| is(info, name)) {
                return Err(unknown(name));
            }
        }
        chosen.retain(|(_, info)| names.iter().any(|name| is(info, name)));
    }
    if p.path.is_some() != (p.action == Action::Path) {
        return Err(invalid("path"));
    }
    if p.action == Action::Path && chosen.len() != 1 {
        return Err(invalid("names"));
    }
    if p.action == Action::Reload
        && let Some(space) = crate::model_space(&snapshot)
    {
        if !links::has_home(space) {
            // The images of a drawing from a package.
            links::home(&[space], None, ctx.session(), false);
        }
        if p.names.is_none() {
            crate::image::redraw(ctx)?;
        }
    }
    for (link, info) in chosen {
        match p.action {
            Action::List => {}
            Action::Reload => {
                if !links::has_home(link) {
                    links::home(&[link], None, ctx.session(), false);
                }
                reload(ctx, link)?;
            }
            Action::Unload => {
                let mode = Value::String("not_loaded".to_owned());
                ctx.txn()?
                    .modify(link, FieldPath::new("load_mode"), Some(mode))?;
            }
            Action::Detach => detach(ctx, link)?,
            Action::Bind => bind(ctx, link, &name_of(&info), kept)?,
            Action::Path => {
                let path = p.path.clone().unwrap_or_default();
                links::check(ctx.session(), &path)?;
                ctx.txn()?
                    .modify(link, FieldPath::new("path"), Some(Value::String(path)))?;
                links::home(&[link], None, ctx.session(), false);
                reload(ctx, link)?;
            }
        }
    }
    Ok(())
}

fn manage(ctx: &mut Context<'_>, p: ManageParams) -> Result<ManageResult> {
    let mut kept = Vec::new();
    change(ctx, &p, &mut kept)?;
    kept.sort();
    kept.dedup();
    let snapshot = ctx.txn()?.snapshot().clone();
    let references = all(&snapshot).into_iter().map(|(link, info)| {
        let (found, status) = status(&snapshot, link, &info);
        Reference {
            name: name_of(&info),
            found: found.map(|p| p.to_string_lossy().into_owned()),
            status,
            overlay: info.overlay,
            placements: placements(&snapshot, link).len(),
            path: info.path,
        }
    });
    Ok(ManageResult {
        references: references.collect(),
        kept,
    })
}

fn attach_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(PromptInput::Text(path)) = state.answer("path") else {
        return Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1))));
    };
    let overlay = |a: &arc_command::Answer| keyword_of(&a.input) == Some("overlay");
    let overlay = state.answers.iter().any(overlay);
    let words = if overlay {
        Vec::new()
    } else {
        vec![option("overlay", OPTION_OVERLAY, Some('o'))]
    };
    match placement(state, words) {
        Ok(given) => given.with(serde_json::json!({"path": path, "overlay": overlay})),
        Err(prompt) => Ok(Step::Ask(*prompt)),
    }
}

fn manage_next(state: &PromptState<'_>) -> Result<Step> {
    let Some(action) = state.answer("action").and_then(keyword_of) else {
        let words = Accept::keywords([
            option("list", OPTION_LIST, Some('l')),
            option("reload", OPTION_RELOAD, Some('r')),
            option("unload", OPTION_UNLOAD, Some('u')),
            option("detach", OPTION_DETACH, Some('d')),
            option("bind", OPTION_BIND, Some('b')),
            option("path", OPTION_PATH, Some('p')),
        ]);
        let prompt = Prompt::new("action", ACTION.message_id, words);
        return Ok(Step::Ask(
            prompt.with_default(PromptInput::Keyword("list".to_owned())),
        ));
    };
    if action == "list" {
        return done(serde_json::json!({"action": action}));
    }
    let Some(PromptInput::Text(name)) = state.answer("name") else {
        let prompt = Prompt::new("name", NAME.message_id, text(1));
        let first = all(state.snapshot).into_iter().next();
        return Ok(Step::Ask(match first {
            Some((_, info)) => prompt.with_default(PromptInput::Text(name_of(&info))),
            None => prompt,
        }));
    };
    let names = (name != "*").then_some([name]);
    if action != "path" {
        return done(serde_json::json!({"action": action, "names": names}));
    }
    match state.answer("path") {
        Some(PromptInput::Text(path)) => {
            done(serde_json::json!({"action": action, "names": names, "path": path}))
        }
        _ => Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1)))),
    }
}

fn manage_check(state: &PromptState<'_>, prompt: &Prompt, input: &PromptInput) -> Result<()> {
    match (prompt.key.as_str(), input) {
        ("name", PromptInput::Text(name)) if name != "*" => {
            style_named(state.snapshot, LINK_TYPE, name)
                .map(drop)
                .ok_or_else(|| unknown(name))
        }
        _ => accept_all(state, prompt, input),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(ATTACH, ATTACH_LABEL, ATTACH_DESCRIPTION, attach)
            .with_permissions([Permission::Edit, Permission::FileRead])
            .with_prompt(machine(attach_next, super::insert::check)),
        spec(MANAGE, MANAGE_LABEL, MANAGE_DESCRIPTION, manage)
            .with_permissions([Permission::Edit, Permission::FileRead])
            .with_prompt(machine(manage_next, manage_check)),
    ]
}
