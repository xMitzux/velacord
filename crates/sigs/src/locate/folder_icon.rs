use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Isa,
      Op,
      RegSet,
      Value,
      flow::Val,
   },
   locate::{
      entry_hookable,
      parts::{
         ElementId,
         Tag,
      },
      rail,
      scale_fade::ScaleFadeLayout,
      stack_arity,
      terms::{
         Term,
         evaluate,
      },
   },
   pick::Pick,
};

pub const MEDIA_BADGE: &[u8] = b"guild-folder-media-badge";
pub const FOLDER: &[u8] = b"folder";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FolderGrid {
   pub draw:       usize,
   pub arity:      Option<usize>,
   pub takes_name: bool,
   pub make_id:    Option<usize>,
   pub id:         Option<ElementId>,
}

pub const ID_BYTES: usize = 0x80;

impl FolderGrid {
   pub fn check(
      &self,
      isa: Isa,
      fade: impl FnOnce() -> Found<ScaleFadeLayout>,
   ) -> Found<ElementId> {
      let unnamed = match isa {
         Isa::X86_64 { win64: true } => Some(10),
         Isa::X86_64 { win64: false } => Some(9),
         Isa::Aarch64 => self.takes_name.then_some(8),
         Isa::Thumb2 => return Err("no folder grid on Thumb-2".to_owned()),
      };
      let args = unnamed.map(|args| args + if self.takes_name { 2 } else { 0 });
      if self.arity != args {
         return Err(format!(
            "the folder grid reads {:?} arguments, not {args:?}",
            self.arity
         ));
      }
      let id = match self.id {
         Some(id) => id,
         None => fade()?.named.id,
      };
      if id.kind.at >= ID_BYTES || id.key > ID_BYTES - 8 {
         return Err(format!("the ElementId {id:#x?} is past {ID_BYTES:#x}"));
      }
      Ok(id)
   }
}

pub fn folder_grid(ix: &Index<'_>) -> Found<FolderGrid> {
   let folders = ix.func(rail::loader(ix, rail::FOLDER)?)?;
   let (grid, takes_name) = grid(ix, &folders)?;
   entry_hookable(ix, grid.start)?;
   let (folder_id, id) = match id_constructor(ix, &folders, grid.start) {
      Ok(ctor) => {
         let id = (ix.isa != Isa::Aarch64).then(|| built_id(ix, ctor));
         (Some(ctor), id.transpose()?)
      },
      Err(called) => {
         let id = InlinedId::find(ix, &folders, grid.start)
            .map_err(|inlined| format!("{called}, {inlined}"))?;
         (None, Some(id))
      },
   };
   Ok(FolderGrid {
      draw: grid.start,
      arity: stack_arity(ix, &grid),
      takes_name,
      make_id: folder_id,
      id,
   })
}

fn grid<'ix>(ix: &'ix Index<'ix>, folders: &Func<'_>) -> Found<(Func<'ix>, bool)> {
   const STUB: usize = 12;
   const NAME_REACH: usize = 0x80;
   const PLACES: usize = 2;
   let badges = ix.text_uses(MEDIA_BADGE).flat_map(|site| {
      let stub = ix
         .function(site)
         .filter(|func| ix.outlined(func.start, STUB).is_some());
      stub.map_or_else(|| vec![site], |stub| ix.call_sites(stub.start))
   });
   let badges = badges.collect::<Vec<_>>();
   let drawn_by_folders = |func: &Func<'_>| {
      let sites = func.flat_call_sites();
      sites.len() == PLACES && sites.iter().all(|&site| folders.holds(site))
   };
   let calls = folders.calls_at();
   let given_name = |&badge: &usize| {
      let next = calls.iter().find(|&&(site, _)| site > badge);
      next
         .filter(|&&(site, _)| site - badge <= NAME_REACH)
         .map(|&(_, callee)| callee)
   };
   let inside = badges.iter().filter(|&&badge| folders.holds(badge));
   let named = inside.map(given_name).collect::<Option<Vec<_>>>();
   let named = named
      .unwrap_or_default()
      .into_iter()
      .filter_map(|func| ix.func(func).ok());
   let named = ix.funcs(named.filter(&drawn_by_folders).map(|func| func.start));
   let takes_name = !named.is_empty();
   let grids = if takes_name {
      named
   } else {
      let loaders = ix.funcs(badges.iter().copied());
      loaders.filter(|func| func.start != folders.start && drawn_by_folders(func))
   };
   Ok((
      grids.one("the folder grid the folders draw twice")?,
      takes_name,
   ))
}

const fn stacked(value: Val) -> Option<isize> {
   if let Val::Stack(at) = value {
      Some(at)
   } else {
      None
   }
}

fn is_folder(ix: &Index<'_>, text: Val, len: Val) -> bool {
   let named = |at: usize| ix.image.read(at, FOLDER.len()) == Some(FOLDER);
   len == Val::Imm(FOLDER.len() as u64) && matches!(text, Val::Addr(at) if named(at))
}

fn id_constructor(ix: &Index<'_>, folders: &Func<'_>, grid: usize) -> Found<usize> {
   let body = folders.flat_body();
   let ids = body.calls().filter(|&(_, callee)| callee == grid);
   let ids = ids
      .filter_map(|(line, _)| stacked(line.after_slot(0)))
      .collect::<Vec<_>>();
   let ctors = body.calls().filter(|(line, _)| {
      stacked(line.slot()).is_some_and(|slot| ids.contains(&slot))
         && is_folder(ix, line.after_slot(0), line.after_slot(1))
   });
   ctors
      .map(|(_, callee)| callee)
      .agreed("the folder id the grid is named with")
}

fn built_id(ix: &Index<'_>, ctor: usize) -> Found<ElementId> {
   let out = Term::Arg(ix.isa.returns_through()?);
   let (mut tags, mut hashes) = (Vec::new(), Vec::new());
   evaluate(ix, &ix.func(ctor)?.flat_steps(), |now| {
      let Some((value, place)) = now.step.op.store() else {
         return;
      };
      let Some(at) = now
         .reg(place.base)
         .past(&out)
         .map(|past| past + place.offset)
      else {
         return;
      };
      match (now.value(value), place.size) {
         (Term::Number(tag), 1) => tags.push((at, tag)),
         (Term::Returned(_), 8) => hashes.push(at),
         _ => {},
      }
   });
   let (at, tag) = tags
      .into_iter()
      .single(&format!("ElementId tag {ctor:#x} writes"))?;
   let key = hashes
      .into_iter()
      .single(&format!("ElementId hash {ctor:#x} writes"))?;
   let field =
      |at: isize| usize::try_from(at).map_err(|_| format!("{ctor:#x} writes before its slot"));
   let kind = Tag {
      at:    field(at)?,
      value: u8::try_from(tag).map_err(|_| format!("{ctor:#x} writes tag {tag:#x}"))?,
   };
   Ok(ElementId {
      kind,
      key: field(key)?,
   })
}

struct Kept {
   line:  usize,
   at:    isize,
   size:  u8,
   value: Value,
   held:  Val,
}

struct InlinedId {
   body:  Body,
   kept:  Vec<Kept>,
   id:    isize,
   named: usize,
   grid:  usize,
}

impl InlinedId {
   fn find(ix: &Index<'_>, folders: &Func<'_>, grid: usize) -> Found<ElementId> {
      let body = folders.flat_body();
      let grids = body.calls().filter(|&(_, callee)| callee == grid);
      let ids = grids.filter_map(|(line, _)| Some((stacked(line.after_slot(0))?, line.at)));
      let ids = ids.collect::<Vec<_>>();
      let id = ids
         .iter()
         .map(|&(id, _)| id)
         .agreed("id in the frame that names the grids")?;
      let kept = body.lines().flat_map(|line| {
         let stores = line.op().stores();
         stores.filter_map(move |(value, place)| {
            Some(Kept {
               line: line.at,
               at: stacked(line.reg(place.base))? + place.offset,
               size: place.size,
               value,
               held: line.value(value),
            })
         })
      });
      let inlined = Self {
         kept: kept.collect(),
         id,
         named: ids[0].1,
         grid,
         body,
      };
      inlined.layout(ix)
   }

   fn last(&self, before: usize, at: isize, size: u8) -> Option<&Kept> {
      let mut kept = self.kept.iter().rev();
      kept.find(|kept| kept.line < before && kept.at == at && kept.size == size)
   }

   fn field(&self, at: isize, size: u8) -> Option<Val> {
      let kept = self.last(self.named, self.id + at, size)?;
      match kept.held {
         Val::Spilled { slot, bias: 0 } => {
            Some(
               self
                  .last(kept.line, slot, size)
                  .map_or(Val::Unknown, |kept| kept.held),
            )
         },
         held => Some(held),
      }
   }

   fn layout(&self, ix: &Index<'_>) -> Found<ElementId> {
      const LAST: isize = (ID_BYTES - 16).cast_signed();
      let mut texts = (8..=LAST).step_by(8);
      let is_name = |&at: &isize| {
         let (text, len) = (self.field(at, 8), self.field(at + 8, 8));
         text
            .zip(len)
            .is_some_and(|(text, len)| is_folder(ix, text, len))
      };
      let name = texts
         .find(is_name)
         .ok_or("the inlined folder id holds no name")?;
      let Some(Val::Imm(tag)) = self.field(0, 1) else {
         return Err("the inlined folder id has no tag".to_owned());
      };
      let keys = (8..name).step_by(8).filter(|&at| self.is_hash(ix, at));
      let key = keys.single("folder id kept in the inlined ElementId")?;
      let tag = u8::try_from(tag).map_err(|_| format!("the folder id's tag is {tag:#x}"))?;
      Ok(ElementId {
         kind: Tag {
            at:    0,
            value: tag,
         },
         key:  key.unsigned_abs(),
      })
   }

   fn is_hash(&self, ix: &Index<'_>, at: isize) -> bool {
      let Some(kept) = self.last(self.named, self.id + at, 8) else {
         return false;
      };
      let calls = self
         .body
         .calls()
         .take_while(|(line, _)| line.at < kept.line);
      let calls = calls.filter(|&(_, callee)| callee != self.grid);
      let hashers =
         calls.filter_map(|(line, callee)| Some((line.at, callee, stacked(line.arg(0))?)));
      let Some((hashed, write, hasher)) = hashers.last() else {
         return false;
      };
      let starts_empty = |state: isize| {
         let mut counts = self.kept.iter().rev().filter(|kept| kept.line < hashed);
         let count = counts.find(|kept| kept.at == state + 8);
         count.is_some_and(|count| count.held == Val::Imm(0))
      };
      let mut between = self.body.lines().take(kept.line).skip(hashed);
      between.any(|line| {
         let load = line.op().load().filter(|(_, place)| place.size == 8);
         let from = load.filter(|&(into, _)| kept.value == Value::Reg(into));
         let from = from.and_then(|(_, place)| Some(stacked(line.reg(place.base))? + place.offset));
         from.is_some_and(|from| starts_empty(from) && keeps_one_word(ix, write, from - hasher))
      })
   }
}

fn keeps_one_word(ix: &Index<'_>, write: usize, state: isize) -> bool {
   const SMALL: usize = 0x100;
   let (Some(this), Some(word)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return false;
   };
   let Some(func) = ix.func(write).ok().filter(|func| func.size() <= SMALL) else {
      return false;
   };
   let steps = func.steps();
   let [hashers, words] = [this, word].map(|arg| RegSet::along(ix.isa, &steps, arg));
   let (mut keeps, mut counts) = (false, false);
   for ((step, hasher), word) in steps.iter().zip(hashers).zip(words) {
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size: 8,
         } => keeps |= offset == state && hasher.has(base) && word.holds(value),
         Op::Load {
            base,
            offset,
            size: 4,
            ..
         } => counts |= offset == state + 8 && hasher.has(base),
         _ => {},
      }
   }
   keeps && counts
}
