use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Op,
      RegSet,
      Value,
      flow::Val,
   },
   locate::{
      arguments_on_stack,
      check_entry_for_hook,
      parts::{
         ElementId,
         Tag,
      },
      rail,
      scale_fade::FadeShape,
      terms::{
         Term,
         evaluate,
      },
   },
   pick::Pick,
};

pub const MEDIA_MARK: &[u8] = b"guild-folder-media-badge";
pub const FOLDER: &[u8] = b"folder";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GridOfFolder {
   pub draw:       usize,
   pub arity:      Option<usize>,
   pub takes_name: bool,
   pub make_id:    Option<usize>,
   pub id:         Option<ElementId>,
}

pub const BYTES_PER_ID: usize = 0x80;

impl GridOfFolder {
   pub fn check(&self, isa: Isa, fade: impl FnOnce() -> Found<FadeShape>) -> Found<ElementId> {
      let unnamed = match isa {
         Isa::X86_64 { win64: true } => Some(10),
         Isa::X86_64 { win64: false } => Some(9),
         Isa::Aarch64 => self.takes_name.then_some(8),
      };
      let args = unnamed.map(|args| args + if self.takes_name { 2 } else { 0 });
      if self.arity != args {
         return Err(format!(
            "the folder grid takes {:?} arguments instead of {args:?}",
            self.arity
         ));
      }
      let id = match self.id {
         Some(id) => id,
         None => fade()?.named.id,
      };
      if id.kind.at >= BYTES_PER_ID || id.key > BYTES_PER_ID - 8 {
         return Err(format!(
            "an ElementId of {id:#x?} goes beyond {BYTES_PER_ID:#x}"
         ));
      }
      Ok(id)
   }
}

pub fn grid_of_folder(ix: &CodeMap<'_>) -> Found<GridOfFolder> {
   let folders = ix.func(rail::loader(ix, rail::FOLDER)?)?;
   let (grid, takes_name) = grid(ix, &folders)?;
   check_entry_for_hook(ix, grid.start)?;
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
   Ok(GridOfFolder {
      draw: grid.start,
      arity: arguments_on_stack(ix, &grid),
      takes_name,
      make_id: folder_id,
      id,
   })
}

fn grid<'ix>(ix: &'ix CodeMap<'ix>, folders: &Func<'_>) -> Found<(Func<'ix>, bool)> {
   const STUB: usize = 12;
   const NAME_SPAN: usize = 0x80;
   const PLACES: usize = 2;
   let badges = ix.text_uses(MEDIA_MARK).flat_map(|site| {
      let stub = ix
         .function(site)
         .filter(|func| ix.outlined(func.start, STUB).is_some());
      stub.map_or_else(|| vec![site], |stub| ix.call_sites(stub.start))
   });
   let badges = badges.collect::<Vec<_>>();
   let drawn_by_folders = |func: &Func<'_>| {
      let sites = func.plain_call_places();
      sites.len() == PLACES && sites.iter().all(|&site| folders.holds(site))
   };
   let calls = folders.calls_near();
   let given_name = |&badge: &usize| {
      let next = calls.iter().find(|&&(site, _)| site > badge);
      next
         .filter(|&&(site, _)| site - badge <= NAME_SPAN)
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

fn asks_if_folder(ix: &CodeMap<'_>, text: Val, len: Val) -> bool {
   let named = |at: usize| ix.image.read(at, FOLDER.len()) == Some(FOLDER);
   len == Val::Imm(FOLDER.len() as u64) && matches!(text, Val::Addr(at) if named(at))
}

fn id_constructor(ix: &CodeMap<'_>, folders: &Func<'_>, grid: usize) -> Found<usize> {
   let body = folders.flat_body();
   let ids = body.calls_to(grid);
   let ids = ids
      .filter_map(|line| stacked(line.after_slot(0)))
      .collect::<Vec<_>>();
   let ctors = body.calls().filter(|(line, _)| {
      stacked(line.slot()).is_some_and(|slot| ids.contains(&slot))
         && asks_if_folder(ix, line.after_slot(0), line.after_slot(1))
   });
   ctors
      .map(|(_, callee)| callee)
      .agreed("which folder the grid belongs to")
}

fn built_id(ix: &CodeMap<'_>, ctor: usize) -> Found<ElementId> {
   let out = Term::Arg(ix.isa.returns_through()?);
   let (mut tags, mut hashes) = (Vec::new(), Vec::new());
   evaluate(ix, &ix.func(ctor)?.plain_steps(), |now| {
      let Some((value, place)) = now.step.op.store() else {
         return;
      };
      let Some(at) = now.reg(place.base).past(&out).map(|past| past + place.disp) else {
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
      .single(&format!("{ctor:#x} writing the tag of an ElementId"))?;
   let key = hashes
      .into_iter()
      .single(&format!("{ctor:#x} writing the hash of an ElementId"))?;
   let field = |at: isize| {
      usize::try_from(at).map_err(|_| format!("{ctor:#x} starts writing ahead of its slot"))
   };
   let kind = Tag {
      at:    field(at)?,
      value: u8::try_from(tag).map_err(|_| format!("{ctor:#x} sets the tag {tag:#x}"))?,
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
   fn find(ix: &CodeMap<'_>, folders: &Func<'_>, grid: usize) -> Found<ElementId> {
      let body = folders.flat_body();
      let grids = body.calls_to(grid);
      let ids = grids.filter_map(|line| Some((stacked(line.after_slot(0))?, line.at)));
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
               at: stacked(line.reg(place.base))? + place.disp,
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
         Val::Parked { slot, shift_by: 0 } => {
            Some(
               self
                  .last(kept.line, slot, size)
                  .map_or(Val::Unknown, |kept| kept.held),
            )
         },
         held => Some(held),
      }
   }

   fn layout(&self, ix: &CodeMap<'_>) -> Found<ElementId> {
      const LAST: isize = (BYTES_PER_ID - 16).cast_signed();
      let mut texts = (8..=LAST).step_by(8);
      let is_name = |&at: &isize| {
         let (text, len) = (self.field(at, 8), self.field(at + 8, 8));
         text
            .zip(len)
            .is_some_and(|(text, len)| asks_if_folder(ix, text, len))
      };
      let name = texts
         .find(is_name)
         .ok_or("the inlined folder id holds no name")?;
      let Some(Val::Imm(tag)) = self.field(0, 1) else {
         return Err("the folder's id has no tag here".to_owned());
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

   fn is_hash(&self, ix: &CodeMap<'_>, at: isize) -> bool {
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
         let from = from.and_then(|(_, place)| Some(stacked(line.reg(place.base))? + place.disp));
         from.is_some_and(|from| starts_empty(from) && keeps_one_word(ix, write, from - hasher))
      })
   }
}

fn keeps_one_word(ix: &CodeMap<'_>, write: usize, state: isize) -> bool {
   const SMALL: usize = 0x100;
   let [this, word] = ix.isa.first_args();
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
            disp,
            size: 8,
         } => keeps |= disp == state && hasher.has(base) && word.holds(value),
         Op::Load {
            base,
            disp,
            size: 4,
            ..
         } => counts |= disp == state + 8 && hasher.has(base),
         _ => {},
      }
   }
   keeps && counts
}
