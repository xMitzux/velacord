use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Regs,
         Val,
      },
   },
   locate::{
      rail,
      scale_fade::ScaleFadeLayout,
   },
   one,
};

pub const MEDIA_BADGE: &[u8] = b"guild-folder-media-badge";
pub const FOLDER: &[u8] = b"folder";
const MAX_SOURCE: isize = 0x40;
const GRID_SITES: usize = 2;
const WORD_COUNT: isize = 8;
const ZERO: Reg = 31;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FolderGrid {
   pub grid:       usize,
   pub layer:      usize,
   pub args:       Option<usize>,
   pub mask_size:  usize,
   pub layout:     LayerLayout,
   pub source:     usize,
   pub folder_id:  Option<usize>,
   pub id:         Option<IdLayout>,
   pub takes_name: bool,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct IdLayout {
   pub tag_at: usize,
   pub tag:    u8,
   pub key_at: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct LayerLayout {
   pub size:   usize,
   pub source: usize,
   pub fields: usize,
   pub image:  u16,
}

pub const FIELDS: usize = 9;
pub const MASK_SIZES: [usize; 2] = [0x1B8, 0x1E0];
pub const SOURCE_BYTES: usize = 0x20;
pub const LAYER_BYTES: usize = 0x40;
pub const ID_BYTES: usize = 0x80;

impl FolderGrid {
   pub fn check(&self, isa: Isa, fade: impl FnOnce() -> Found<ScaleFadeLayout>) -> Found<IdLayout> {
      let name = if self.takes_name { 2 } else { 0 };
      let args = match isa {
         Isa::X86_64 { win64: true } => Some(10 + name),
         Isa::X86_64 { win64: false } => Some(9 + name),
         Isa::Aarch64 if self.takes_name => Some(8 + name),
         Isa::Aarch64 => None,
         Isa::Thumb2 => return Err("no folder grid on Thumb-2".to_owned()),
      };
      if self.args != args {
         return Err(format!(
            "the folder grid reads {:?} arguments, not {args:?}",
            self.args
         ));
      }
      if !MASK_SIZES.contains(&self.mask_size) {
         return Err(format!(
            "the folder mask is {:#x} bytes, not one of {MASK_SIZES:#x?}",
            self.mask_size
         ));
      }
      let layout = &self.layout;
      if layout.source != SOURCE_BYTES
         || layout.size > LAYER_BYTES
         || !(layout.source..=layout.source + 4).contains(&layout.fields)
         || layout.fields + 2 * FIELDS > layout.size
      {
         return Err(format!(
            "a layer is {:#x} bytes from a {:#x} byte source with fields at {:#x}, not up to \
             {LAYER_BYTES:#x} from {SOURCE_BYTES:#x}",
            layout.size, layout.source, layout.fields
         ));
      }
      let id = if let Some(id) = self.id {
         id
      } else {
         let fade = fade()?;
         IdLayout {
            tag_at: fade.element_id_tag_off,
            tag:    fade.element_id_tag,
            key_at: fade.element_id_key,
         }
      };
      for (at, len) in [(id.tag_at, 1), (id.key_at, 8)] {
         if at.checked_add(len).is_none_or(|end| end > ID_BYTES) {
            return Err(format!(
               "an ElementId field at {at:#x} is past {ID_BYTES:#x}"
            ));
         }
      }
      Ok(id)
   }
}

#[derive(Clone, Copy)]
struct Put {
   at:    isize,
   size:  u8,
   value: Option<u64>,
}

pub fn folder_grid(ix: &Index<'_>, img_new: usize) -> Found<FolderGrid> {
   const NAME_REACH: usize = 0x80;
   const OUTLINED: usize = 12;
   let folders = rail::loader(ix, rail::FOLDER)?;
   let loads = ix
      .text(MEDIA_BADGE)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .flat_map(|(site, _)| {
         match ix.function(site) {
            Some(stub) if ix.outlined(stub.start, OUTLINED).is_some() => ix.call_sites(stub.start),
            _ => vec![site],
         }
      })
      .collect::<Vec<_>>();
   let called_from_folders = |func: usize| {
      ix.func(func).is_ok_and(|func| {
         let sites = func.flat_call_sites();
         sites.len() == GRID_SITES
            && sites
               .iter()
               .all(|&site| ix.function(site).is_some_and(|func| func.start == folders))
      })
   };
   let folder_calls = ix.func(folders)?.calls_at();
   let mut named = loads
      .iter()
      .filter(|&&site| ix.function(site).is_some_and(|func| func.start == folders))
      .map(|&load| {
         folder_calls
            .iter()
            .find(|&&(site, _)| site > load)
            .filter(|&&(site, _)| site - load <= NAME_REACH)
            .map(|&(_, callee)| callee)
      })
      .collect::<Option<Vec<_>>>()
      .unwrap_or_default();
   named.sort_unstable();
   named.dedup();
   named.retain(|&callee| called_from_folders(callee));
   let mut loaders = loads
      .iter()
      .filter_map(|&site| ix.function(site).map(|func| func.start))
      .filter(|&loader| loader != folders && called_from_folders(loader))
      .collect::<Vec<_>>();
   loaders.sort_unstable();
   loaders.dedup();
   let takes_name = !named.is_empty();
   let grids = if takes_name { named } else { loaders };
   let grid = one(
      &format!("the folder grid {folders:#x} calls from {GRID_SITES} places"),
      &grids,
   )?;
   crate::locate::entry_hookable(ix, grid)?;

   let (layer, mut layout) = layer_push(ix, grid)?;
   let (size, mask_size) = push_sizes(ix, layer)?;
   let least = layout.fields + 2 * FIELDS;
   if size < least {
      return Err(format!(
         "{layer:#x} copies {size:#x} bytes of a layer sized at {least:#x} or more"
      ));
   }
   layout.size = size;
   let (folder_id, id) = match folder_id(ix, folders, grid) {
      Ok(ctor) => {
         let id = (ix.isa != Isa::Aarch64)
            .then(|| id_layout(ix, ctor))
            .transpose()?;
         (Some(ctor), id)
      },
      Err(err) => {
         let id = inlined_id(ix, folders, grid).map_err(|inlined| format!("{err}, {inlined}"))?;
         (None, Some(id))
      },
   };
   Ok(FolderGrid {
      grid,
      args: crate::locate::stack_arity(ix, &ix.func(grid)?),
      layer,
      mask_size,
      layout,
      source: source_from_str(ix, img_new, layout.source)?,
      folder_id,
      id,
      takes_name,
   })
}

fn layer_push(ix: &Index<'_>, grid: usize) -> Found<(usize, LayerLayout)> {
   const RDI: Reg = 7;
   const RSI: Reg = 6;
   const RCX: Reg = 1;
   let isa = ix.isa;
   let (Some(out), Some(this), Some(arg)) = (isa.slot(), isa.slot_arg(0), isa.slot_arg(1)) else {
      return Err("no registers for a layer push".to_owned());
   };
   let steps = ix.func(grid)?.flat_steps();
   let mut puts = Vec::<Put>::new();
   let mut moved = Vec::<(isize, isize)>::new();
   let mut found = Vec::new();
   flow::walk(isa, &steps, |_, step, regs| {
      let val = |reg: Reg| regs[usize::from(reg)];
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } => {
            if let Val::Stack(at) = val(base) {
               puts.push(Put {
                  at: at + offset,
                  size,
                  value: known(value, regs),
               });
               if let Value::Reg(reg) = value
                  && let Val::Spilled { slot, bias: 0 } = val(reg)
               {
                  moved.push((at + offset, slot));
               }
            }
         },
         Op::StorePair {
            values,
            base,
            offset,
            size,
         } => {
            if let Val::Stack(at) = val(base) {
               for (reg, past) in values.into_iter().zip([0, isize::from(size)]) {
                  puts.push(Put {
                     at: at + offset + past,
                     size,
                     value: known(Value::Reg(reg), regs),
                  });
               }
            }
         },
         Op::Call(callee) => {
            if let (Val::Stack(_), Val::Stack(_), Val::Stack(slot)) =
               (val(out), val(this), val(arg))
            {
               let mut layouts = layer_layouts(&puts, slot);
               if layouts.is_empty()
                  && let Some(from) = built_at(&moved, slot)
               {
                  layouts = layer_layouts(&puts, from);
               }
               if !layouts.is_empty() {
                  found.push((callee, layouts));
               }
            }
            puts.clear();
            moved.clear();
         },
         _ if flow::calls(step) => {
            puts.clear();
            moved.clear();
         },
         _ if crate::locate::rep_movsb(ix, step) => {
            if let (Val::Stack(to), Val::Stack(from), Val::Imm(len)) =
               (val(RDI), val(RSI), val(RCX))
            {
               let words = usize::try_from(len).map_or(0, |len| len.min(LAYER_BYTES) / 8);
               moved.extend(
                  (0..)
                     .step_by(8)
                     .take(words)
                     .map(|past: isize| (to + past, from + past)),
               );
            }
         },
         _ => {},
      }
   });
   match &found[..] {
      [(push, layouts)] => {
         Ok((
            *push,
            one(&format!("the layer layout {grid:#x} pushes"), layouts)?,
         ))
      },
      _ => {
         Err(format!(
            "{grid:#x} pushes {} layers built in its frame",
            found.len()
         ))
      },
   }
}

fn built_at(moved: &[(isize, isize)], slot: isize) -> Option<isize> {
   let end = slot.checked_add_unsigned(LAYER_BYTES)?;
   let mut deltas = moved
      .iter()
      .filter(|&&(to, _)| (slot..end).contains(&to))
      .map(|&(to, from)| to - from);
   let delta = deltas.next()?;
   deltas.all(|other| other == delta).then_some(slot - delta)
}

fn layer_layouts(puts: &[Put], slot: isize) -> Vec<LayerLayout> {
   let last = |offset: isize, size: u8| {
      let (start, end) = (slot + offset, slot + offset + isize::from(size));
      puts
         .iter()
         .rev()
         .find(|put| put.at < end && start < put.at + isize::from(put.size))
         .map(|put| (put, start, end))
   };
   let at = |offset: isize, size: u8| {
      last(offset, size)
         .filter(|&(put, start, _)| put.at == start && put.size == size)
         .map(|(put, ..)| put)
   };
   let covered = |offset: isize| {
      last(offset, 2)
         .is_some_and(|(put, start, end)| put.at <= start && end <= put.at + isize::from(put.size))
   };
   (8..=MAX_SOURCE)
      .step_by(8)
      .flat_map(|source| [(source, source), (source, source + 4)])
      .filter_map(|(source, fields)| {
         let image = u16::try_from(at(fields, 2)?.value?).ok()?;
         if !(1..=6).all(|field| covered(fields + 2 * field)) {
            return None;
         }
         let extent = at(fields + 14, 4)?.value?;
         let (width, height) = (extent & 0xFFFF, extent >> 16);
         if width != height || width == 0 {
            return None;
         }
         Some(LayerLayout {
            size: 0,
            source: usize::try_from(source).ok()?,
            fields: usize::try_from(fields).ok()?,
            image,
         })
      })
      .collect()
}

fn push_sizes(ix: &Index<'_>, push: usize) -> Found<(usize, usize)> {
   let isa = ix.isa;
   let (Some(out), Some(this), Some(layer)) = (isa.slot(), isa.slot_arg(0), isa.slot_arg(1)) else {
      return Err("no registers for a layer push".to_owned());
   };
   let (Some(dst), Some(src), Some(len)) = (isa.arg(0), isa.arg(1), isa.arg(2)) else {
      return Err("no registers for a copy".to_owned());
   };
   let func = ix.func(push)?;
   let steps = func.steps();
   let read = reach(isa, &steps, layer, false)
      .ok_or_else(|| format!("{push:#x} reads no layer, or before it"))?;
   let calls_out = |step: &Step| {
      flow::calls(step)
         || matches!(step.op, Op::Jump(target) if !(func.start..func.end).contains(&target))
   };
   let carries = |entry: Reg, arg: Reg| {
      let mut carried = Vec::with_capacity(steps.len());
      flow::follow(isa, &steps, entry, |step, holds| {
         carried.push(calls_out(step) && holds(arg));
      });
      carried
   };
   let copies = carries(out, dst)
      .into_iter()
      .zip(carries(this, src))
      .map(|(into_slot, from_self)| into_slot && from_self)
      .collect::<Vec<_>>();
   let mut lengths = Vec::new();
   flow::walk(isa, &steps, |index, _, regs| {
      if copies.get(index) == Some(&true) {
         lengths.push(match regs[usize::from(len)] {
            Val::Imm(value) => usize::try_from(value).ok(),
            _ => None,
         });
      }
   });
   let mask = one(&format!("the copy of self {push:#x} returns"), &lengths)?
      .ok_or_else(|| format!("{push:#x} copies self by no constant length"))?;
   Ok((read, mask))
}

fn source_from_str(ix: &Index<'_>, img_new: usize, bytes: usize) -> Found<usize> {
   let isa = ix.isa;
   let (Some(out), Some(ptr), Some(len)) = (isa.slot(), isa.slot_arg(0), isa.slot_arg(1)) else {
      return Err("no registers for a string".to_owned());
   };
   let steps = ix.func(img_new)?.flat_steps();
   let takes = |reg: Reg| {
      let mut sites = Vec::new();
      let mut index = 0;
      flow::follow(isa, &steps, reg, |step, holds| {
         if matches!(step.op, Op::Call(_)) && holds(reg) {
            sites.push(index);
         }
         index += 1;
      });
      sites
   };
   let lens = takes(len);
   let strings = takes(ptr)
      .into_iter()
      .filter(|site| lens.contains(site))
      .collect::<Vec<_>>();
   let mut sized = Vec::new();
   flow::walk(isa, &steps, |index, step, regs| {
      if let Op::Call(callee) = step.op
         && strings.contains(&index)
         && matches!(regs[usize::from(out)], Val::Stack(_))
         && ix
            .func(callee)
            .is_ok_and(|func| reach(isa, &func.steps(), out, true) == Some(bytes))
      {
         sized.push(callee);
      }
   });
   sized.sort_unstable();
   sized.dedup();
   one(
      &format!(
         "the source {img_new:#x} builds, of {} calls taking its string",
         strings.len()
      ),
      &sized,
   )
}

fn reach(isa: Isa, steps: &[Step], reg: Reg, stores: bool) -> Option<usize> {
   let mut end = 0;
   let mut before = false;
   flow::follow(isa, steps, reg, |step, holds| {
      let (store, base, offset, bytes) = match step.op {
         Op::Load {
            base, offset, size, ..
         } => (false, base, offset, isize::from(size)),
         Op::Store {
            base, offset, size, ..
         } => (true, base, offset, isize::from(size)),
         Op::LoadPair {
            base, offset, size, ..
         } => (false, base, offset, 2 * isize::from(size)),
         Op::StorePair {
            base, offset, size, ..
         } => (true, base, offset, 2 * isize::from(size)),
         _ => return,
      };
      if store == stores && holds(base) {
         before |= offset < 0;
         end = end.max(offset + bytes);
      }
   });
   usize::try_from(end).ok().filter(|&end| !before && end > 0)
}

fn folder_id(ix: &Index<'_>, folders: usize, grid: usize) -> Found<usize> {
   let isa = ix.isa;
   let (Some(out), Some(ptr), Some(len)) = (isa.slot(), isa.slot_arg(0), isa.slot_arg(1)) else {
      return Err("no registers for an element id".to_owned());
   };
   let name = |at: usize| ix.image.read(at, FOLDER.len()) == Some(FOLDER);
   let steps = ix.func(folders)?.flat_steps();
   let mut built = Vec::new();
   let mut named = Vec::new();
   flow::walk(isa, &steps, |_, step, regs| {
      let Op::Call(callee) = step.op else {
         return;
      };
      let val = |reg: Reg| regs[usize::from(reg)];
      match (val(out), val(ptr), val(len)) {
         (Val::Stack(slot), Val::Addr(at), Val::Imm(n)) if n == FOLDER.len() as u64 && name(at) => {
            built.push((callee, slot));
         },
         (_, Val::Stack(id), _) if callee == grid => named.push(id),
         _ => {},
      }
   });
   let mut ctors = built
      .iter()
      .filter(|&&(_, slot)| named.contains(&slot))
      .map(|&(callee, _)| callee)
      .collect::<Vec<_>>();
   ctors.sort_unstable();
   ctors.dedup();
   one("the folder id the grid is named with", &ctors)
}

struct StackStore {
   index: usize,
   at:    isize,
   size:  u8,
   value: Val,
   reg:   Option<Reg>,
}

fn inlined_id(ix: &Index<'_>, folders: usize, grid: usize) -> Found<IdLayout> {
   let isa = ix.isa;
   let (Some(this), Some(id_arg)) = (isa.arg(0), isa.slot_arg(0)) else {
      return Err("no registers for an element id".to_owned());
   };
   let steps = ix.func(folders)?.flat_steps();
   let mut stores = Vec::new();
   let mut loads = Vec::new();
   let mut calls = Vec::new();
   let mut named = Vec::new();
   flow::walk(isa, &steps, |index, step, regs| {
      let val = |reg: Reg| regs[usize::from(reg)];
      let stored = |reg: Reg| {
         if isa == Isa::Aarch64 && reg == ZERO {
            Val::Imm(0)
         } else {
            val(reg)
         }
      };
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } => {
            if let Val::Stack(at) = val(base) {
               let (value, reg) = match value {
                  Value::Imm(value) => (Val::Imm(value), None),
                  Value::Reg(reg) => (stored(reg), Some(reg)),
               };
               stores.push(StackStore {
                  index,
                  at: at + offset,
                  size,
                  value,
                  reg,
               });
            }
         },
         Op::StorePair {
            values,
            base,
            offset,
            size,
         } => {
            if let Val::Stack(at) = val(base) {
               let halves = [offset, offset + isize::from(size)];
               for (reg, offset) in values.into_iter().zip(halves) {
                  stores.push(StackStore {
                     index,
                     at: at + offset,
                     size,
                     value: stored(reg),
                     reg: Some(reg),
                  });
               }
            }
         },
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } => {
            if let Val::Stack(at) = val(base) {
               loads.push((index, reg, at + offset));
            }
         },
         Op::Call(callee) => {
            if callee == grid {
               if let Val::Stack(id) = val(id_arg) {
                  named.push((index, id));
               }
            } else if let Val::Stack(hasher) = val(this) {
               calls.push((index, callee, hasher));
            }
         },
         _ => {},
      }
   });
   let Some(&(first, id)) = named.first() else {
      return Err("the grid is named by no id in the frame".to_owned());
   };
   if named.iter().any(|&(_, other)| other != id) {
      return Err(format!("the grids are named by different ids: {named:x?}"));
   }
   let last = |at: isize, size: u8| {
      stores
         .iter()
         .rev()
         .find(|store| store.index < first && store.at == id + at && store.size == size)
   };
   let value = |at: isize, size: u8| {
      let store = last(at, size)?;
      let Val::Spilled { slot, bias: 0 } = store.value else {
         return Some(store.value);
      };
      stores
         .iter()
         .rev()
         .find(|source| source.index < store.index && source.at == slot && source.size == size)
         .map(|source| source.value)
   };
   let mut names = (8..=ID_BYTES.cast_signed() - 16).step_by(8).filter(|&at| {
      matches!(value(at, 8), Some(Val::Addr(name))
         if ix.image.read(name, FOLDER.len()) == Some(FOLDER))
         && matches!(value(at + 8, 8), Some(Val::Imm(len))
            if len == FOLDER.len() as u64)
   });
   let name = names.next().ok_or("the inlined folder id holds no name")?;
   let Some(Val::Imm(tag)) = value(0, 1) else {
      return Err("the inlined folder id has no tag".to_owned());
   };
   let mut keys = Vec::new();
   for at in (8..name).step_by(8) {
      let Some(StackStore {
         index,
         reg: Some(reg),
         ..
      }) = last(at, 8)
      else {
         continue;
      };
      let Some(&(hashed, callee, hasher)) = calls.iter().rev().find(|&&(call, ..)| call < *index)
      else {
         continue;
      };
      let fresh = |count: isize| {
         stores
            .iter()
            .rev()
            .find(|store| store.index < hashed && store.at == count)
            .is_some_and(|store| store.value == Val::Imm(0))
      };
      let kept = loads.iter().any(|&(load, into, from)| {
         (hashed..*index).contains(&load)
            && into == *reg
            && fresh(from + WORD_COUNT)
            && keeps_single_word(ix, callee, from - hasher)
      });
      if kept {
         keys.push(at);
      }
   }
   let key = one("the folder id kept in the inlined ElementId", &keys)?;
   Ok(IdLayout {
      tag_at: 0,
      tag:    u8::try_from(tag).map_err(|_| format!("the folder id's tag is {tag:#x}"))?,
      key_at: key.unsigned_abs(),
   })
}

fn keeps_single_word(ix: &Index<'_>, write: usize, kept: isize) -> bool {
   let isa = ix.isa;
   let (Some(this), Some(word)) = (isa.arg(0), isa.arg(1)) else {
      return false;
   };
   let Some(func) = ix.func(write).ok().filter(|func| func.size() <= 0x100) else {
      return false;
   };
   let steps = func.steps();
   let hashers = crate::locate::selectable::holders(isa, &steps, this);
   let words = crate::locate::selectable::holders(isa, &steps, word);
   let keeps = steps
      .iter()
      .zip(hashers.iter().zip(&words))
      .any(|(step, (hasher, word))| {
         matches!(step.op, Op::Store { value: Value::Reg(value), base, offset, size: 8 }
         if offset == kept && hasher & 1 << base != 0 && word & 1 << value != 0)
      });
   let counts = steps.iter().zip(&hashers).any(|(step, hasher)| {
      matches!(step.op, Op::Load { base, offset, size: 4, .. }
         if offset == kept + WORD_COUNT && hasher & 1 << base != 0)
   });
   keeps && counts
}

fn id_layout(ix: &Index<'_>, ctor: usize) -> Found<IdLayout> {
   let isa = ix.isa;
   let slot = isa.slot().ok_or("no return slot register")?;
   let ret = isa.ret();
   let steps = ix.func(ctor)?.flat_steps();
   let mut through = Vec::new();
   let mut index = 0;
   flow::follow(isa, &steps, slot, |step, holds| {
      if let Op::Store { base, .. } = step.op
         && holds(base)
      {
         through.push(index);
      }
      index += 1;
   });
   let mut tags = Vec::new();
   let mut keys = Vec::new();
   let mut returned = false;
   flow::walk(isa, &steps, |index, step, regs| {
      if let Op::Store {
         value,
         offset,
         size,
         ..
      } = step.op
         && through.contains(&index)
      {
         match (value, size, known(value, regs)) {
            (_, 1, Some(tag)) => tags.push((offset, tag)),
            (Value::Reg(reg), 8, None) if reg == ret && returned => keys.push(offset),
            _ => {},
         }
      }
      returned = flow::calls(step) || returned && step.writes & 1 << ret == 0;
   });
   let (tag_at, tag) = one(&format!("the ElementId tag {ctor:#x} writes"), &tags)?;
   let key_at = one(&format!("the ElementId hash {ctor:#x} writes"), &keys)?;
   Ok(IdLayout {
      tag_at: usize::try_from(tag_at)
         .map_err(|_| format!("{ctor:#x} writes a tag before its slot"))?,
      tag:    u8::try_from(tag).map_err(|_| format!("{ctor:#x} writes tag {tag:#x}"))?,
      key_at: usize::try_from(key_at)
         .map_err(|_| format!("{ctor:#x} writes a hash before its slot"))?,
   })
}

fn known(value: Value, regs: &Regs) -> Option<u64> {
   match value {
      Value::Imm(value) => Some(value),
      Value::Reg(reg) => {
         match regs[usize::from(reg)] {
            Val::Imm(value) => Some(value),
            _ => None,
         }
      },
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Put,
      layer_layouts,
   };

   const SLOT: isize = -0x100;

   fn layer() -> Vec<Put> {
      let put = |at: isize, size: u8, value: u64| {
         Put {
            at: SLOT + at,
            size,
            value: Some(value),
         }
      };
      let mut puts = vec![put(0x20, 2, 1)];
      puts.extend((0x22..0x2E).step_by(2).map(|at| put(at, 2, 0)));
      puts.push(put(0x2E, 4, 0x0013_0013));
      puts
   }

   #[test]
   fn a_field_holds_the_last_store_covering_exactly_it() {
      let mut puts = layer();
      puts.push(Put {
         at:    SLOT + 0x38,
         size:  8,
         value: None,
      });
      puts.push(Put {
         at:    SLOT + 0x2E,
         size:  4,
         value: Some(0x0030_0030),
      });
      let layouts = layer_layouts(&puts, SLOT);
      assert_eq!(layouts.len(), 1);
      assert_eq!(layouts[0].source, 0x20);
      assert_eq!(layouts[0].fields, 0x20);
   }

   #[test]
   fn radii_stored_at_once_after_a_gap_still_read() {
      let put = |at: isize, size: u8, value: Option<u64>| {
         Put {
            at: SLOT + at,
            size,
            value,
         }
      };
      let puts = [
         put(0x24, 2, Some(1)),
         put(0x26, 8, None),
         put(0x2E, 2, None),
         put(0x30, 2, None),
         put(0x32, 4, Some(0x0013_0013)),
      ];
      let layouts = layer_layouts(&puts, SLOT);
      assert_eq!(layouts.len(), 1);
      assert_eq!((layouts[0].source, layouts[0].fields), (0x20, 0x24));
   }

   #[test]
   fn a_later_store_overlapping_a_field_rejects_the_layer() {
      let mut puts = layer();
      puts.push(Put {
         at:    SLOT + 0x30,
         size:  2,
         value: Some(0),
      });
      assert!(layer_layouts(&puts, SLOT).is_empty());
   }
}
