//! Copies entities from one snapshot into the document of a command: another drawing, or an earlier
//! state of the same one. The layers, styles, patterns and blocks that the entities use come along. A
//! definition whose name the document already has is not copied: the entities use the document's own.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use arc_base::{Error, ObjectId, Result};
use arc_command::Context;
use arc_doc::link::LINK_TYPE;
use arc_doc::{FieldPath, Header, Snapshot, Value};
use arc_draft::image::{IMAGE, field};
use arc_draft::types::{BLOCK, ENTITIES, SPACE, entity, table};
use arc_draft_dxf::fields::name_of;

use crate::draw::create::Creator;
use crate::error::codes;
use crate::modify::{follows, refer_changes};
use crate::select::candidates::entities_of;
use crate::text::style_named;

/// The index of the path in the values of a link object.
const LINK_PATH: usize = 1;

/// What [`transplant`] made.
pub(crate) struct Transplanted {
    /// The copies, in the order of the sources.
    pub(crate) ids: Vec<ObjectId>,
    /// The names of the definitions that differ in the two drawings; the document's own hold.
    pub(crate) kept: BTreeSet<String>,
}

struct Transplant<'s> {
    source: &'s Snapshot,
    /// The document before the copy.
    target: Snapshot,
    /// The object of the document that stands for an object of the source.
    map: BTreeMap<ObjectId, ObjectId>,
    /// The objects of the source still to copy, with the owner of their copies.
    queue: VecDeque<(ObjectId, Option<ObjectId>)>,
    kept: BTreeSet<String>,
}

/// Copies the entities `ids` of `source` into the space or block `owner`. With `order` the copies are
/// drawn above the entities it knows; without it they keep their draw order.
///
/// # Errors
///
/// The lookup errors of the source, `base.cancelled` and the errors of the transaction.
pub(crate) fn transplant(
    ctx: &mut Context<'_>,
    source: &Snapshot,
    ids: &[ObjectId],
    owner: ObjectId,
    mut order: Option<&mut Creator>,
) -> Result<Transplanted> {
    let mut work = Transplant::new(ctx, source);
    let mut copies = Vec::with_capacity(ids.len());
    for id in ids {
        copies.push(work.enqueue(ctx, *id, Some(owner)));
    }
    let mut done = 0_usize;
    while let Some((id, owner)) = work.queue.pop_front() {
        if done.is_multiple_of(256) {
            ctx.checkpoint()?;
        }
        // The entities asked for are the first of the queue.
        let order = match order.as_deref_mut() {
            Some(creator) if done < ids.len() => Some(creator.take_order()?),
            _ => None,
        };
        work.copy(ctx, id, owner, order)?;
        done += 1;
    }
    Ok(Transplanted {
        ids: copies,
        kept: work.kept,
    })
}

/// Copies the definition `block` of `source` with its content. With `into` that block of the document,
/// whose content was erased, gets the content, the base point, the unit and the attributes. The first of
/// `ids` is the block of the document.
///
/// # Errors
///
/// As [`transplant`].
pub(crate) fn transplant_block(
    ctx: &mut Context<'_>,
    source: &Snapshot,
    block: ObjectId,
    into: Option<ObjectId>,
) -> Result<Transplanted> {
    let mut work = Transplant::new(ctx, source);
    let new = if let Some(own) = into {
        work.map.insert(block, own);
        for member in entities_of(source, block) {
            work.enqueue(ctx, member, Some(own));
        }
        let values = source.get(source.resolve(block)?)?.values.clone();
        for (name, index) in [
            ("base_point", table::BLOCK_BASE),
            ("unit", table::BLOCK_UNIT),
            ("attributes", table::BLOCK_ATTRIBUTES),
        ] {
            let value = match values.get(index).cloned().flatten() {
                Some(value) => work.mapped_value(ctx, value)?,
                None => None,
            };
            ctx.txn()?.modify(own, FieldPath::new(name), value)?;
        }
        own
    } else {
        work.mapped(ctx, block)?
            .ok_or_else(|| Error::new(codes::SELECTION_INVALID))?
    };
    while let Some((id, owner)) = work.queue.pop_front() {
        ctx.checkpoint()?;
        work.copy(ctx, id, owner, None)?;
    }
    Ok(Transplanted {
        ids: vec![new],
        kept: work.kept,
    })
}

impl<'s> Transplant<'s> {
    fn new(ctx: &Context<'_>, source: &'s Snapshot) -> Self {
        Self {
            source,
            target: ctx.snapshot().clone(),
            map: BTreeMap::new(),
            queue: VecDeque::new(),
            kept: BTreeSet::new(),
        }
    }

    /// Gives `id` a copy, which the queue makes later.
    fn enqueue(
        &mut self,
        ctx: &mut Context<'_>,
        id: ObjectId,
        owner: Option<ObjectId>,
    ) -> ObjectId {
        let new: ObjectId = ctx.new_id();
        self.map.insert(id, new);
        self.queue.push_back((id, owner));
        new
    }

    fn copy(
        &mut self,
        ctx: &mut Context<'_>,
        id: ObjectId,
        owner: Option<ObjectId>,
        order: Option<i64>,
    ) -> Result<()> {
        let handle = self.source.resolve(id)?;
        let key = self
            .source
            .type_key(handle)
            .map(|key| key.as_str().to_owned())
            .unwrap_or_default();
        let mut values = self.source.get(handle)?.values.clone();
        if follows(&key) {
            // A dimension or hatch lets go of the entities that do not come along.
            let changes =
                refer_changes(self.source, id, |e| self.map.contains_key(&e).then_some(e))?;
            let registry = self.source.registry();
            let fields = registry.get(&key).map(|decl| &decl.schema.fields);
            for (name, value) in changes {
                let index = fields.and_then(|f| f.iter().position(|field| field.name == name));
                if let Some(slot) = index.and_then(|i| values.get_mut(i)) {
                    *slot = value;
                }
            }
        }
        if key == LINK_TYPE
            && let Some(Some(Value::String(path))) = values.get_mut(LINK_PATH)
            && let Some(copy) = self.map.get(&id)
        {
            *path = crate::links::carry(id, path, *copy);
        }
        if key == IMAGE
            && let Some(Some(Value::String(path))) = values.get_mut(field::PATH)
            && let Some(from) = crate::model_space(self.source)
            && let Some(to) = crate::model_space(ctx.txn()?.snapshot())
        {
            *path = crate::links::carry_image(from, path, to);
        }
        for slot in &mut values {
            if let Some(value) = slot.take() {
                *slot = self.mapped_value(ctx, value)?;
            }
        }
        if let (Some(order), Some(slot)) = (order, values.get_mut(entity::DRAW_ORDER)) {
            *slot = Some(Value::I64(order));
        }
        let new = self.map.get(&id).copied();
        let new = new.ok_or_else(|| Error::new(codes::SELECTION_INVALID))?;
        let header = Header {
            owner,
            ..Header::default()
        };
        ctx.txn()?.create(&key, new, header, values)?;
        Ok(())
    }

    /// `value` with the objects of the document in its references; `None` for a reference to an object
    /// that does not come along. The depth is that of the declared type.
    fn mapped_value(&mut self, ctx: &mut Context<'_>, value: Value) -> Result<Option<Value>> {
        Ok(Some(match value {
            Value::Reference(id) => match self.mapped(ctx, id)? {
                Some(id) => Value::Reference(id),
                None => return Ok(None),
            },
            Value::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.extend(self.mapped_value(ctx, item)?);
                }
                Value::List(out)
            }
            Value::Map(entries) => {
                let mut out = BTreeMap::new();
                for (key, item) in entries {
                    if let Some(item) = self.mapped_value(ctx, item)? {
                        out.insert(key, item);
                    }
                }
                Value::Map(out)
            }
            Value::Record(fields) => {
                let mut out = Vec::with_capacity(fields.len());
                for field in fields {
                    out.push(match field {
                        Some(field) => self.mapped_value(ctx, field)?,
                        None => None,
                    });
                }
                Value::Record(out)
            }
            other => other,
        }))
    }

    /// The object of the document for the object `id` of the source: a definition of the name in the
    /// document, else a copy. `None` for an entity or space that does not come along.
    fn mapped(&mut self, ctx: &mut Context<'_>, id: ObjectId) -> Result<Option<ObjectId>> {
        if let Some(new) = self.map.get(&id) {
            return Ok(Some(*new));
        }
        let Ok(handle) = self.source.resolve(id) else {
            return Ok(None);
        };
        let key = self.source.type_key(handle).map_or("", |key| key.as_str());
        if ENTITIES.contains(&key) || key == SPACE {
            return Ok(None);
        }
        if let Some(name) = name_of(self.source, Some(id))
            && let Some(own) = style_named(&self.target, key, &name)
        {
            if own != id {
                let there = self.target.get(self.target.resolve(own)?)?;
                if there.values != self.source.get(handle)?.values {
                    self.kept.insert(name);
                }
            }
            self.map.insert(id, own);
            return Ok(Some(own));
        }
        let new = self.enqueue(ctx, id, None);
        if key == BLOCK {
            for member in entities_of(self.source, id) {
                self.enqueue(ctx, member, Some(new));
            }
        }
        Ok(Some(new))
    }
}
