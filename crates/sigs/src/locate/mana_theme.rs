use phoenix_hook::{
   arm64::Insn,
   image::Format,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         Val,
         follow,
         walk,
      },
   },
   one,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ManaThemeLayout {
   pub theme_ref:        usize,
   pub colors_ref:       usize,
   pub pre_filter:       usize,
   pub arc_theme_colors: usize,
   pub arc_colors_data:  usize,
   pub base_theme:       usize,
   pub gradient_tag:     usize,
   pub gradient_none:    u8,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ManaTheme {
   pub set_global:    usize,
   pub sync_pool:     usize,
   pub sync_theme:    usize,
   pub pool_set:      Option<usize>,
   pub drop_in_place: usize,
   pub size:          usize,
   pub get_mut:       usize,
   pub colors_size:   usize,
   pub table_size:    usize,
   pub layout:        ManaThemeLayout,
}

pub fn mana_theme(ix: &Index<'_>) -> Found<ManaTheme> {
   let globals = locate_global(ix);
   let starts = globals.iter().map(|func| func.start).collect::<Vec<_>>();
   if let [global] = globals[..] {
      return from_global(ix, global, &starts);
   }
   let mut missed = Vec::new();
   let found = globals
      .iter()
      .filter_map(|&global| {
         from_global(ix, global, &starts)
            .map_err(|err| missed.push(format!("{:#x}: {err}", global.start)))
            .ok()
      })
      .collect::<Vec<_>>();
   match <[ManaTheme; 1]>::try_from(found) {
      Ok([theme]) => Ok(theme),
      Err(found) => {
         Err(format!(
            "App::global::<ManaTheme> matched {} times, {} decode: {}",
            globals.len(),
            found.len(),
            missed.join("; ")
         ))
      },
   }
}

fn from_global(ix: &Index<'_>, global: Func<'_>, readers: &[usize]) -> Found<ManaTheme> {
   let type_ids = candidate_type_ids(ix, global);
   if type_ids.is_empty() {
      return Err(format!("ManaTheme TypeId not found in {global:?}"));
   }
   let (set_global, drop_in_place, size) = locate_set_global(ix, &type_ids)?;
   let sync_theme = locate_sync_theme(ix, set_global, readers)?;
   let sync_pool = locate_sync_pool(ix, set_global, sync_theme, readers)?;
   let get_mut = locate_get_mut(ix)?;
   let colors_size = decode_colors_size(ix, get_mut)?;
   let (theme_ref, colors_ref, pre_filter) = decode_drop_layout(ix, drop_in_place, size)?;
   let ((base_theme, arc_theme_colors, arc_colors_data, gradient_tag, gradient_none), eqs) =
      decode_eq_layout(ix, global, size)?;
   let pool_set = locate_pool_set(ix, set_global, sync_pool, &eqs).ok();
   let table_size = decode_table_size(ix, drop_in_place, arc_colors_data, colors_size)?;
   Ok(ManaTheme {
      set_global,
      sync_pool,
      sync_theme,
      pool_set,
      drop_in_place,
      size,
      get_mut,
      colors_size,
      table_size,
      layout: ManaThemeLayout {
         theme_ref,
         colors_ref,
         pre_filter,
         arc_theme_colors,
         arc_colors_data,
         base_theme,
         gradient_tag,
         gradient_none,
      },
   })
}

fn locate_global<'ix>(ix: &'ix Index<'ix>) -> Vec<Func<'ix>> {
   const TYPE_NAME: &[u8] = b"mana_gpui::theme::ManaTheme";

   let mut candidates = Vec::new();
   for hit in ix.text(TYPE_NAME) {
      candidates.extend(ix.loaders(hit..hit + 1));
   }
   candidates.sort_unstable_by_key(|func| func.start);
   candidates.dedup_by_key(|func| func.start);
   candidates
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum TypeIdAt {
   Data(usize),
   Imm(u64),
}

fn candidate_type_ids(ix: &Index<'_>, global: Func<'_>) -> Vec<TypeIdAt> {
   const HEAD: usize = 32;

   let steps = global.steps();
   let head = &steps[..steps.len().min(HEAD)];
   let mut ids = Vec::new();
   let mut halves = Vec::new();
   let mut pending_addr: Option<(u8, usize)> = None;
   for step in head {
      match step.op {
         Op::Imm { value, .. } if value > u64::from(u32::MAX) => halves.push(TypeIdAt::Imm(value)),
         Op::Global {
            target,
            store: false,
         } if !ix.image.is_code(target) => {
            ids.push(target);
         },
         Op::Addr { reg, target } if !ix.image.is_code(target) => {
            if let Some((prev_reg, prev_target)) = pending_addr {
               if prev_reg == reg {
                  ids.push(target);
                  pending_addr = None;
                  continue;
               }
               ids.push(prev_target);
            }
            pending_addr = Some((reg, target));
         },
         Op::Load { .. } | Op::CmpMem { .. } | Op::Branch(_) | Op::Call(_) => {
            if let Some((_, target)) = pending_addr.take() {
               ids.push(target);
            }
         },
         _ => {},
      }
   }
   if let Some((_, target)) = pending_addr {
      ids.push(target);
   }
   let mut ids = ids
      .into_iter()
      .map(TypeIdAt::Data)
      .chain(halves)
      .collect::<Vec<_>>();
   ids.sort_unstable();
   ids.dedup();
   ids
}

fn read_mana_vtable(ix: &Index<'_>, vtable: usize) -> Option<(usize, usize)> {
   if ix.image.is_code(vtable) {
      return None;
   }
   let width = ix.image.pointer_width;
   let drop_fn = ix.image.read_usize(vtable)?;
   let size = ix.image.read_usize(vtable + width)?;
   let align = ix.image.read_usize(vtable + 2 * width)?;
   if ix.image.is_code(drop_fn)
      && (0x80..=0x200).contains(&size)
      && size.is_multiple_of(8)
      && align == 8
   {
      Some((drop_fn, size))
   } else {
      None
   }
}

fn allocates_and_captures_arg1(ix: &Index<'_>, steps: &[crate::index::Step], size: usize) -> bool {
   let (Some(arg0), Some(arg1)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return false;
   };
   let head = &steps[..steps.len().min(20)];
   let captures_arg1 = head.iter().any(|step| {
      matches!(
         step.op,
         Op::Move { src, .. } if src == arg1
      ) || matches!(
         step.op,
         Op::Store {
            value: Value::Reg(reg),
            size: 8,
            ..
         } if reg == arg1
      )
   });
   if !captures_arg1 {
      return false;
   }

   let mut arg0_is_size = false;
   let mut arg1_is_align = false;
   for step in steps {
      match step.op {
         Op::Imm { reg, value } => {
            if reg == arg0 {
               arg0_is_size = value == size as u64;
            } else if reg == arg1 {
               arg1_is_align = value == 8;
            }
         },
         Op::Call(_) => {
            if arg0_is_size && arg1_is_align {
               return true;
            }
            arg0_is_size = false;
            arg1_is_align = false;
         },
         Op::Move { dst, .. } | Op::Load { reg: dst, .. } | Op::Offset { reg: dst, .. } => {
            if dst == arg0 {
               arg0_is_size = false;
            } else if dst == arg1 {
               arg1_is_align = false;
            }
         },
         _ => {},
      }
   }
   false
}

fn locate_set_global(ix: &Index<'_>, type_ids: &[TypeIdAt]) -> Found<(usize, usize, usize)> {
   let mut found = Vec::new();
   for &type_id in type_ids {
      let users = match type_id {
         TypeIdAt::Data(slot) => ix.loaders(slot..slot + 1).into_iter().collect::<Vec<_>>(),
         TypeIdAt::Imm(half) => {
            let mut users = ix
               .image
               .find_bytes(&half.to_le_bytes())
               .into_iter()
               .filter_map(|hit| ix.function(hit))
               .filter(|func| {
                  func
                     .steps()
                     .iter()
                     .any(|step| matches!(step.op, Op::Imm { value, .. } if value == half))
               })
               .collect::<Vec<_>>();
            users.dedup_by_key(|func| func.start);
            users
         },
      };
      for func in users {
         let steps = func.steps();
         let notifies = steps.iter().any(|step| {
            matches!(
               step.op,
               Op::Imm { value: 3, .. }
                  | Op::Store {
                     value: Value::Imm(3),
                     size: 2 | 4,
                     ..
                  }
            )
         });
         if !notifies {
            continue;
         }
         let vtable = steps.iter().find_map(|step| {
            let Op::Addr { target, .. } = step.op else {
               return None;
            };
            let (drop_fn, size) = read_mana_vtable(ix, target)?;
            allocates_and_captures_arg1(ix, &steps, size).then_some((drop_fn, size))
         });
         if let Some((drop_fn, size)) = vtable {
            found.push((func.start, drop_fn, size));
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   one("App::set_global::<ManaTheme>", &found)
}

fn last_token(isa: Isa, steps: &[Step]) -> Option<usize> {
   let mut offsets = steps
      .iter()
      .filter_map(|step| {
         let Op::Offset { base, offset, .. } = step.op else {
            return None;
         };
         let offset = usize::try_from(offset).ok()?;
         (base != isa.sp() && (4..0x10_000).contains(&offset) && offset.is_multiple_of(4))
            .then_some(offset)
      })
      .collect::<Vec<_>>();
   offsets.sort_unstable();
   offsets.dedup();
   let last = *offsets.last().filter(|&&last| last >= 0x400)?;
   (offsets.len() * 4 + 0x20 >= last).then_some(last)
}

fn writes_through(ix: &Index<'_>, lookup: &Func<'_>) -> bool {
   lookup.callers().iter().any(|caller| {
      let steps = caller.steps();
      steps
         .iter()
         .enumerate()
         .filter(|(_, step)| step.op == Op::Call(lookup.start))
         .any(|(at, _)| {
            let mut slots = vec![ix.isa.ret()];
            for step in steps[at + 1..].iter().take(8) {
               match step.op {
                  Op::Call(_) => return false,
                  Op::Move { dst, src } if slots.contains(&src) => slots.push(dst),
                  Op::Store {
                     base,
                     offset: 0,
                     size: 4,
                     ..
                  } if slots.contains(&base) => return true,
                  Op::Move { dst: reg, .. }
                  | Op::Imm { reg, .. }
                  | Op::Addr { reg, .. }
                  | Op::Offset { reg, .. }
                  | Op::Load { reg, .. }
                  | Op::LoadIndexed { reg, .. } => slots.retain(|&slot| slot != reg),
                  _ => {},
               }
            }
            false
         })
   })
}

fn locate_get_mut(ix: &Index<'_>) -> Found<usize> {
   const TOKENS: [&[u8]; 6] = [
      b"background-base-lowest",
      b"background-brand",
      b"text-default",
      b"activity-timebar-progress-background",
      b"android-navigation-scrim-background",
      b"badge-premium-background-gradient-end",
   ];

   let mut starts = TOKENS
      .iter()
      .flat_map(|token| ix.text(token))
      .flat_map(|hit| {
         ix.loaders(hit..hit + 1)
            .into_iter()
            .map(|func| func.start)
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   starts.sort_unstable();
   starts.dedup();

   let lookups = starts
      .into_iter()
      .filter_map(|start| ix.func(start).ok())
      .filter(|func| last_token(ix.isa, &func.flat_steps()).is_some())
      .collect::<Vec<_>>();
   let writers = lookups
      .iter()
      .filter(|func| writes_through(ix, func))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   if let [start] = writers[..] {
      return Ok(start);
   }

   let mut scored = lookups
      .iter()
      .map(|func| {
         let u32_loads = func
            .steps()
            .iter()
            .filter(|step| matches!(step.op, Op::Load { size: 4, .. }))
            .count();
         (u32_loads, func.start)
      })
      .collect::<Vec<_>>();
   scored.sort_unstable();

   match scored[..] {
      [(0, start)] => Ok(start),
      [(0, start), (hi, _)] if hi > 0 => Ok(start),
      _ => {
         Err(format!(
            "SemanticColors::get_mut could not be distinguished among {:#x?}, written through \
             {writers:#x?}",
            scored.iter().map(|&(_, start)| start).collect::<Vec<_>>()
         ))
      },
   }
}

fn decode_colors_size(ix: &Index<'_>, get_mut: usize) -> Found<usize> {
   let last = last_token(ix.isa, &ix.func(get_mut)?.flat_steps())
      .ok_or_else(|| format!("SemanticColors max token offset not found in {get_mut:#x}"))?;
   Ok((last + 4).next_multiple_of(8))
}

fn decode_table_size(
   ix: &Index<'_>,
   drop_in_place: usize,
   arc_colors_data: usize,
   colors_size: usize,
) -> Found<usize> {
   const MOST_EXTRA: usize = 0x40;
   let mut seen = vec![drop_in_place];
   let mut next = vec![drop_in_place];
   for _ in 0..3 {
      let mut further = Vec::new();
      for start in next {
         let Ok(func) = ix.func(start) else {
            continue;
         };
         for step in func.steps() {
            match step.op {
               Op::Imm { value, .. } => {
                  let table = usize::try_from(value)
                     .ok()
                     .and_then(|value| value.checked_sub(arc_colors_data));
                  if let Some(table) = table
                     && (colors_size..=colors_size + MOST_EXTRA).contains(&table)
                     && table.is_multiple_of(8)
                  {
                     return Ok(table);
                  }
               },
               Op::Call(target) | Op::Jump(target) if !seen.contains(&target) => {
                  seen.push(target);
                  further.push(target);
               },
               _ => {},
            }
         }
      }
      next = further;
   }
   Err(format!("the size of Discord's color table was not found from {drop_in_place:#x}"))
}

fn collect_self_regs(
   steps: &[crate::index::Step],
   arg0: u8,
) -> (Vec<u8>, Vec<(u8, isize)>) {
   let mut regs = vec![arg0];
   let mut spills = Vec::new();
   for step in steps {
      match step.op {
         Op::Move { dst, src } if regs.contains(&src) && !regs.contains(&dst) => {
            regs.push(dst);
         },
         Op::Store {
            value: Value::Reg(src),
            base,
            offset,
            size: 8,
         } if regs.contains(&src) => {
            let slot = (base, offset);
            if !spills.contains(&slot) {
               spills.push(slot);
            }
         },
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if spills.contains(&(base, offset)) && !regs.contains(&reg) => {
            regs.push(reg);
         },
         _ => {},
      }
   }
   (regs, spills)
}

fn decode_drop_layout(
   ix: &Index<'_>,
   drop_in_place: usize,
   size: usize,
) -> Found<(usize, usize, usize)> {
   let arg0 = ix
      .isa
      .arg(0)
      .ok_or_else(|| "ISA has no arg0 register".to_owned())?;
   let func = ix.func(drop_in_place)?;
   let steps = func.steps();
   let (self_regs, _) = collect_self_regs(&steps, arg0);

   let theme_ref = steps
      .iter()
      .take_while(|step| !matches!(step.op, Op::Atomic { .. }))
      .find_map(|step| {
         let (Op::Load {
            base,
            offset,
            size: 8,
            ..
         }
         | Op::CmpMem {
            base,
            offset,
            size: 8,
            ..
         }) = step.op
         else {
            return None;
         };
         let off = usize::try_from(offset).ok()?;
         (self_regs.contains(&base) && off < size && off.is_multiple_of(8)).then_some(off)
      })
      .ok_or_else(|| format!("ManaTheme::theme_ref offset not found in {drop_in_place:#x}"))?;

   let mut last_off: Option<usize> = None;
   let mut colors_and_inner: Option<(usize, usize)> = None;
   for step in &steps {
      match step.op {
         Op::Offset { base, offset, .. } if self_regs.contains(&base) => {
            if let Ok(off) = usize::try_from(offset)
               && off > theme_ref
               && off < size
               && off.is_multiple_of(8)
            {
               last_off = Some(off);
            }
         },
         Op::Jump(target) if !(func.start..func.end).contains(&target) => {
            if let Some(off) = last_off {
               colors_and_inner = Some((off, target));
               break;
            }
         },
         _ => {},
      }
   }
   let (colors_ref, inner_addr) = colors_and_inner.ok_or_else(|| {
      format!("ManaTheme::colors_ref offset and inner drop not found in {drop_in_place:#x}")
   })?;

   let inner = ix.func(inner_addr)?;
   let inner_steps = inner.steps();
   let (inner_regs, _) = collect_self_regs(&inner_steps, arg0);
   let pre_filter_rel = inner_steps
      .iter()
      .find_map(|step| {
         let Op::Load {
            base,
            offset,
            size: 8,
            ..
         } = step.op
         else {
            return None;
         };
         let off = usize::try_from(offset).ok()?;
         (inner_regs.contains(&base)
            && off > 0
            && colors_ref + off < size
            && off.is_multiple_of(8))
         .then_some(off)
      })
      .ok_or_else(|| format!("ManaTheme::pre_filter offset not found in {inner_addr:#x}"))?;

   Ok((theme_ref, colors_ref, colors_ref + pre_filter_rel))
}

fn locate_sync_theme(ix: &Index<'_>, set_global: usize, readers: &[usize]) -> Found<usize> {
   let func = ix.func(set_global)?;
   let shadow_loaders: Vec<usize> = ix
      .literal(b"shadow-low")
      .iter()
      .map(|f| f.start)
      .collect();
   let mut next_callees = Vec::new();
   for caller in func.callers() {
      let calls = caller.calls();
      for pair in calls.windows(2) {
         let reads_theme = || {
            ix.func(pair[1]).is_ok_and(|next| {
               next.calls().first().is_some_and(|&call| {
                  readers.contains(&call)
                     || ix
                        .func(call)
                        .is_ok_and(|first| first.calls().iter().any(|call| readers.contains(call)))
               })
            })
         };
         if pair[0] == set_global
            && (shadow_loaders.binary_search(&pair[1]).is_ok() || reads_theme())
         {
            next_callees.push(pair[1]);
         }
      }
   }
   next_callees.sort_unstable();
   next_callees.dedup();
   one("ManaTheme sync_theme", &next_callees)
}

fn locate_sync_pool(
   ix: &Index<'_>,
   set_global: usize,
   sync_theme: usize,
   readers: &[usize],
) -> Found<usize> {
   let func = ix.func(set_global)?;
   let mut candidates = Vec::new();
   for caller in func.callers() {
      let calls = caller.calls();
      for (idx, pair) in calls.windows(2).enumerate() {
         if pair[0] == set_global && pair[1] == sync_theme {
            for &callee in calls[idx + 2..].iter().take(3) {
               if readers.contains(&callee)
                  || ix
                     .func(callee)
                     .is_ok_and(|cf| cf.calls().iter().any(|call| readers.contains(call)))
               {
                  candidates.push(callee);
               }
            }
         }
      }
   }
   candidates.sort_unstable();
   candidates.dedup();
   one("ManaTheme sync_pool", &candidates)
}

fn locate_pool_set(
   ix: &Index<'_>,
   set_global: usize,
   sync_pool: usize,
   eqs: &[usize],
) -> Found<usize> {
   let func = ix.func(set_global)?;
   let mut callees = Vec::new();
   for caller in func.callers() {
      let calls = caller.calls();
      if calls.contains(&sync_pool) {
         callees.extend(calls.into_iter().filter(|&callee| callee != sync_pool));
      }
   }
   callees.sort_unstable();
   callees.dedup();
   callees.retain(|&callee| {
      ix.func(callee)
         .is_ok_and(|cf| cf.calls().iter().any(|call| eqs.contains(call)))
   });
   one("ManaTheme pool_set", &callees)
}

fn find_arc_offsets(steps: &[crate::index::Step]) -> Option<(usize, usize)> {
   steps.windows(2).enumerate().find_map(|(idx, pair)| {
      let (Op::Cmp { value: 2, .. }, Op::Branch(target)) = (pair[0].op, pair[1].op) else {
         return None;
      };
      let after_branch = &steps[idx + 2..];
      let tag2_off = after_branch
         .iter()
         .take_while(|step| step.at < target)
         .find_map(|step| {
            let Op::Offset { offset, .. } = step.op else {
               return None;
            };
            let off = usize::try_from(offset).ok()?;
            (off > 0 && off < 0x200 && off.is_multiple_of(8)).then_some(off)
         })?;
      let tag1_off = after_branch
         .iter()
         .skip_while(|step| step.at < target)
         .take(4)
         .find_map(|step| {
            let Op::Offset { offset, .. } = step.op else {
               return None;
            };
            let off = usize::try_from(offset).ok()?;
            (off > 0 && off < 0x200 && off.is_multiple_of(8)).then_some(off)
         })?;
      (tag1_off != tag2_off).then_some((tag2_off, tag1_off))
   })
}

fn find_gradient_tag(
   steps: &[crate::index::Step],
   arg0: u8,
   arg1: u8,
   size: usize,
) -> Option<(usize, u8)> {
   steps.iter().enumerate().find_map(|(idx, step)| {
      match step.op {
         Op::CmpMem {
            base,
            offset,
            size: 1,
            value,
         } if base == arg0 => {
            let off = usize::try_from(offset).ok()?;
            let none = u8::try_from(value).ok().filter(|&v| v > 0 && v < 16)?;
            if off >= size {
               return None;
            }
            let pair_matches = steps[idx + 1..].iter().take(4).any(|next| {
               matches!(
                  next.op,
                  Op::CmpMem {
                     base: b2,
                     offset: o2,
                     size: 1,
                     value: v2,
                  } if b2 == arg1 && o2 == offset && v2 == value
               )
            });
            pair_matches.then_some((off, none))
         },
         Op::Load {
            reg,
            base,
            offset,
            size: 1,
         } if base == arg0 => {
            let off = usize::try_from(offset).ok()?;
            if off >= size {
               return None;
            }
            if let Op::Load {
               reg: other,
               base: b2,
               offset: o2,
               size: 1,
            } = steps.get(idx + 1)?.op
               && b2 == arg1
               && o2 == offset
            {
               let cmps = steps[idx + 2..]
                  .iter()
                  .take(4)
                  .filter_map(|next| {
                     match next.op {
                        Op::Cmp { reg: r, value } => Some((r, value)),
                        _ => None,
                     }
                  })
                  .collect::<Vec<_>>();
               return match cmps[..] {
                  [(r1, v1), (r2, v2), ..] if r1 == reg && r2 == other && v1 == v2 => {
                     let none = u8::try_from(v1).ok().filter(|&v| v > 0 && v < 16)?;
                     Some((off, none))
                  },
                  _ => None,
               };
            }
            let Op::Cmp { reg: cmp_reg, value } = steps.get(idx + 1)?.op else {
               return None;
            };
            let none = u8::try_from(value).ok().filter(|&v| v > 0 && v < 16)?;
            if cmp_reg != reg {
               return None;
            }
            let pair_matches = steps[idx + 2..].windows(2).take(4).any(|pair| {
               matches!(
                  (pair[0].op, pair[1].op),
                  (
                     Op::Load {
                        reg: r2,
                        base: b2,
                        offset: o2,
                        size: 1,
                     },
                     Op::Cmp {
                        reg: c2,
                        value: v2,
                     },
                  ) if b2 == arg1 && o2 == offset && c2 == r2 && v2 == value
               )
            });
            pair_matches.then_some((off, none))
         },
         _ => None,
      }
   })
}

type EqLayout = (usize, usize, usize, usize, u8);

fn decode_eq_layout(
   ix: &Index<'_>,
   global: Func<'_>,
   size: usize,
) -> Found<(EqLayout, Vec<usize>)> {
   let arg0 = ix
      .isa
      .arg(0)
      .ok_or_else(|| "ISA has no arg0 register".to_owned())?;
   let arg1 = ix
      .isa
      .arg(1)
      .ok_or_else(|| "ISA has no arg1 register".to_owned())?;

   let mut callees = Vec::new();
   for caller in global.callers() {
      if caller.size() > 1024 {
         continue;
      }
      callees.extend(caller.calls());
   }
   callees.sort_unstable();
   callees.dedup();

   let mut decoded = Vec::new();
   for callee in callees {
      let Ok(func) = ix.func(callee) else {
         continue;
      };
      if func.size() < 64 || func.size() > 1024 {
         continue;
      }
      let steps = func.flat_steps();
      if steps.iter().any(|step| matches!(step.op, Op::Call(_))) {
         continue;
      }
      let Some(base_theme) = steps.iter().take(4).find_map(|step| {
         let Op::Load {
            base,
            offset,
            size: 1,
            ..
         } = step.op
         else {
            return None;
         };
         let off = usize::try_from(offset).ok()?;
         (base == arg0 && off < size).then_some(off)
      }) else {
         continue;
      };
      let Some((arc_colors_data, arc_theme_colors)) = find_arc_offsets(&steps) else {
         continue;
      };
      let Some((gradient_tag, gradient_none)) = find_gradient_tag(&steps, arg0, arg1, size) else {
         continue;
      };
      decoded.push((
         (
            base_theme,
            arc_theme_colors,
            arc_colors_data,
            gradient_tag,
            gradient_none,
         ),
         callee,
      ));
   }

   let eqs = decoded.iter().map(|&(_, eq)| eq).collect();
   let mut layouts = decoded
      .into_iter()
      .map(|(layout, _)| layout)
      .collect::<Vec<_>>();
   layouts.sort_unstable();
   layouts.dedup();
   Ok((one("ManaTheme::eq layout", &layouts)?, eqs))
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SceneDraw {
   pub draw:    usize,
   pub entry:   usize,
   pub quads:   usize,
   pub shadows: Option<usize>,
   #[serde(default)]
   pub clips:   Option<usize>,
   #[serde(default)]
   pub layers:  Option<SceneLayers>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SceneLayers {
   pub list: usize,
   pub size: usize,
}

pub fn scene_draw(ix: &Index<'_>) -> Found<SceneDraw> {
   match ix.isa {
      Isa::Aarch64 | Isa::X86_64 { .. } if ix.image.format == Format::MachO => scene_draw_metal(ix),
      Isa::X86_64 { .. } | Isa::Aarch64 => scene_draw_formatted(ix),
      Isa::Thumb2 => Err("scene draw locator requires x86-64 or arm64".to_owned()),
   }
}

fn scene_draw_formatted(ix: &Index<'_>) -> Found<SceneDraw> {
   const ANCHOR: &[u8] = b"scene too large:";
   let text = one("scene template", &ix.text(ANCHOR))?;
   let formatter = ix
      .loaders(text.saturating_sub(1)..text + 1)
      .one("scene formatter")?;

   let tail = ix
      .image
      .read(text + ANCHOR.len(), 0x100)
      .ok_or("scene template is unmapped")?;
   let tail = &tail[..tail.iter().position(|&b| b == 0).unwrap_or(tail.len())];
   let names = tail.split(|&b| b == 0xC0).skip(1).collect::<Vec<_>>();
   let piece_idx = |name: &[u8]| {
      names
         .iter()
         .position(|piece| piece.windows(name.len()).any(|w| w == name))
   };
   let quad_idx = piece_idx(b"quads").ok_or("scene template has no quads")?;
   let shadow_idx = piece_idx(b"shadows");

   let steps = formatter.steps();
   let template_at = steps
      .iter()
      .find(|step| {
         matches!(
            step.op,
            Op::Addr { target, .. } if target == text || target + 1 == text
         )
      })
      .map_or(formatter.end, |step| step.at);

   let scene_regs: &[u8] = match ix.isa {
      Isa::X86_64 { win64: true } => &[2, 8],
      Isa::X86_64 { win64: false } => &[6, 2],
      Isa::Aarch64 => &[1],
      Isa::Thumb2 => &[],
   };
   let mut matched = Vec::new();
   for &scene_reg in scene_regs {
      let lens = steps
         .iter()
         .take_while(|step| step.at < template_at)
         .filter_map(|step| {
            match step.op {
               Op::Load {
                  size: 8,
                  base,
                  offset,
                  ..
               } if base == scene_reg && offset >= 0x10 => usize::try_from(offset).ok(),
               _ => None,
            }
         })
         .collect::<Vec<_>>();
      if lens.len() == names.len()
         && let Some(quads) = lens[quad_idx].checked_sub(0x10)
      {
         matched.push((
            quads,
            shadow_idx.and_then(|idx| lens[idx].checked_sub(0x10)),
         ));
      }
   }
   matched.sort_unstable();
   matched.dedup();
   let (quads, shadows) = one("Scene::quads offset", &matched)?;

   let draw = formatter.callers().one("renderer draw")?;
   let ptr_disp = isize::try_from(quads + 8).map_err(|_| "quads offset overflows")?;
   let scene_arg = ix.isa.arg(1).ok_or("renderer draw has no scene argument")?;
   let reads = scene_reads(ix, &draw, scene_arg);
   if !reads(&[ptr_disp, ptr_disp + 8]) {
      return Err(format!(
         "renderer draw {:#x} never reads the scene's quads at +{ptr_disp:#x}",
         draw.start
      ));
   }
   if !strides_quads(ix, &draw, quads) {
      return Err("renderer draw never scales quad indices by 160 bytes".to_owned());
   }
   verify_quad_layout(ix)?;
   let shadows = shadows.filter(|&at| {
      isize::try_from(at + 8).is_ok_and(|ptr| reads(&[ptr, ptr + 8])) && shadow_layout_confirmed(ix)
   });
   let (entry, clips) = if matches!(ix.isa, Isa::X86_64 { win64: true }) {
      (scene_entry(ix, draw, scene_arg), clip_shapes(ix, &draw))
   } else {
      (draw.start, None)
   };
   let layers = scene_layers(ix, &draw, quads);
   Ok(SceneDraw {
      draw: draw.start,
      entry,
      quads,
      shadows,
      clips,
      layers,
   })
}

fn scene_layers(ix: &Index<'_>, draw: &Func<'_>, quads: usize) -> Option<SceneLayers> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return None;
   }
   let body = ix.image.read(draw.start, draw.end - draw.start)?;
   let layers = layers_in(body, draw.start as u64).filter(|layers| quads + 0x18 <= layers.size)?;
   let ptr = isize::try_from(layers.list + 8).ok()?;
   reads_arg_field(ix.isa, &draw.steps(), ix.isa.arg(1)?, &[ptr]).then_some(layers)
}

fn layers_in(code: &[u8], ip: u64) -> Option<SceneLayers> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };

   let mut found = Decoder::with_ip(64, code, ip, DecoderOptions::NONE)
      .into_iter()
      .filter(|ins| {
         ins.mnemonic() == Mnemonic::Imul
            && ins.op_count() == 3
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_index() == Register::None
            && ins.op2_kind() == OpKind::Immediate32to64
      })
      .filter_map(|ins| {
         let size = usize::try_from(ins.immediate(2)).ok()?;
         let list = usize::try_from(ins.memory_displacement64()).ok()?.checked_sub(0x10)?;
         (size.is_multiple_of(8) && list.is_multiple_of(8) && list + 0x18 <= size)
            .then_some(SceneLayers { list, size })
      })
      .collect::<Vec<_>>();
   found.dedup();
   one("Scene layers", &found).ok()
}

fn strides_quads(ix: &Index<'_>, draw: &Func<'_>, quads: usize) -> bool {
   let mut candidates = draw.calls();
   candidates.push(draw.start);
   candidates.into_iter().any(|addr| {
      let Ok(func) = ix.func(addr) else {
         return false;
      };
      if ix.isa == Isa::Aarch64 {
         return dx_quad_upload(ix, &func, quads)
            || find_arm64_quads_offset(ix, func) == Some(quads);
      }
      ix.image
         .read(func.start, func.end - func.start)
         .is_some_and(|body| has_x64_quad_stride(body, func.start as u64))
   })
}

fn clip_shapes(ix: &Index<'_>, draw: &Func<'_>) -> Option<usize> {
   const TRANSFORMS: u64 = 0x400;
   const CLIPS: u64 = 0x100;
   let mut uploads = draw
      .calls()
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .flat_map(|callee| callee.calls())
      .collect::<Vec<_>>();
   uploads.sort_unstable();
   uploads.dedup();
   let mut found = Vec::new();
   for func in uploads.into_iter().filter_map(|at| ix.func(at).ok()) {
      let steps = func.steps();
      for arg in (0..4).filter_map(|n| ix.isa.arg(n)) {
         let capped = capped_fields(ix.isa, &steps, arg);
         let len = |cap| {
            capped
               .iter()
               .filter(move |&&(_, c)| c == Some(cap))
               .map(|&(at, _)| at)
         };
         if len(TRANSFORMS).next().is_none() {
            continue;
         }
         let ptr_read = |at: usize| capped.iter().any(|&(read, _)| read + 8 == at);
         found.extend(
            len(CLIPS)
               .filter(|&at| ptr_read(at))
               .filter_map(|at| at.checked_sub(0x10)),
         );
      }
   }
   found.sort_unstable();
   found.dedup();
   one("Scene clip shapes", &found).ok()
}

fn capped_fields(isa: Isa, steps: &[Step], arg: Reg) -> Vec<(usize, Option<u64>)> {
   let mut loads = Vec::new();
   follow(isa, steps, arg, |step, holds| {
      if let Op::Load {
         reg,
         base,
         offset,
         size: 8,
      } = step.op
         && holds(base)
         && let Ok(offset) = usize::try_from(offset)
      {
         loads.push((step.at, reg, offset));
      }
   });
   loads
      .into_iter()
      .map(|(at, reg, offset)| {
         let mut next = steps.iter().skip_while(|step| step.at <= at).take(2);
         let cap = next.find_map(|step| {
            match step.op {
               Op::Cmp { reg: cmp, value } if cmp == reg => Some(value),
               _ => None,
            }
         });
         (offset, cap)
      })
      .collect()
}

fn scene_entry<'ix>(ix: &'ix Index<'ix>, draw: Func<'ix>, scene: Reg) -> usize {
   let mut entry = draw;
   for _ in 0..6 {
      let callers = entry.callers().filter(|caller| {
         caller.start != entry.start && passes_arg(ix, caller, entry.start, scene)
      });
      let Ok(caller) = callers.one("scene draw caller") else {
         break;
      };
      if crate::locate::stack_arity(ix, &caller).is_some_and(|args| args > 4) {
         break;
      }
      entry = caller;
   }
   entry.start
}

fn passes_arg(ix: &Index<'_>, func: &Func<'_>, callee: usize, arg: Reg) -> bool {
   let mut passes = false;
   follow(ix.isa, &func.steps(), arg, |step, holds| {
      passes |= step.op == Op::Call(callee) && holds(arg);
   });
   passes
}

fn scene_reads(ix: &Index<'_>, draw: &Func<'_>, scene: Reg) -> impl Fn(&[isize]) -> bool {
   let mut readers = vec![draw.steps()];
   readers.extend(
      draw
         .calls()
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok())
         .map(|callee| callee.steps()),
   );
   let isa = ix.isa;
   move |disps| {
      readers
         .iter()
         .any(|steps| reads_arg_field(isa, steps, scene, disps))
   }
}

fn reads_arg_field(isa: Isa, steps: &[Step], arg: Reg, disps: &[isize]) -> bool {
   let mut holders = 1u32 << arg;
   let mut slots = Vec::<isize>::new();
   let mut found = false;
   walk(isa, steps, |_, step, regs| {
      let held = |reg: Reg| holders & 1 << reg != 0;
      let slot = |base: Reg, offset: isize| {
         match regs[usize::from(base)] {
            Val::Stack(at) => Some(at + offset),
            _ => None,
         }
      };
      let mut next = holders & !step.writes;
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } => {
            found |= held(base) && disps.contains(&offset);
            if slot(base, offset).is_some_and(|at| slots.contains(&at)) {
               next |= 1 << reg;
            }
         },
         Op::Move { dst, src } if held(src) => next |= 1 << dst,
         Op::Store {
            value: Value::Reg(src),
            base,
            offset,
            size: 8,
         } => {
            if let Some(at) = slot(base, offset) {
               slots.retain(|&kept| kept != at);
               if held(src) {
                  slots.push(at);
               }
            }
         },
         _ => {},
      }
      if matches!(step.op, Op::Call(_)) {
         next &= !isa.caller_saved();
      }
      holders = next;
   });
   found
}

fn verify_quad_layout(ix: &Index<'_>) -> Found<()> {
   let confirmed = layout_confirmed(
      ix,
      b"struct Quad {",
      b"vs_quad",
      &[
         "order: u32",
         "border_style: u32",
         "bounds: Bounds",
         "content_mask: Bounds",
         "background: Background",
         "border_color: Hsla",
         "corner_radii: Corners",
         "border_widths: Edges",
      ],
      &[
         "DrawOrder order;",
         "enum BorderStyle border_style;",
         "struct Bounds_ScaledPixels bounds;",
         "struct ContentMask_ScaledPixels content_mask;",
         "struct Background background;",
         "struct Hsla border_color;",
         "struct Corners_ScaledPixels corner_radii;",
         "struct Edges_ScaledPixels border_widths;",
      ],
      &[
         (b"order", 0),
         (b"border_style", 4),
         (b"bounds", 8),
         (b"content_mask", 24),
         (b"background", 40),
         (b"border_color", 112),
         (b"corner_radii", 128),
         (b"border_widths", 144),
      ],
   );
   if confirmed {
      Ok(())
   } else {
      Err("no shader source or reflection confirms the Quad layout".to_owned())
   }
}

fn shadow_layout_confirmed(ix: &Index<'_>) -> bool {
   layout_confirmed(
      ix,
      b"struct Shadow {",
      b"vs_shadow",
      &[
         "order: u32",
         "blur_radius: f32",
         "bounds: Bounds",
         "corner_radii: Corners",
         "content_mask: Bounds",
         "color: Hsla",
         "shape_bounds: Bounds",
         "shape_corner_radii: Corners",
         "inset: u32",
         "pad: u32",
      ],
      &[
         "DrawOrder order;",
         "ScaledPixels blur_radius;",
         "struct Bounds_ScaledPixels bounds;",
         "struct Corners_ScaledPixels corner_radii;",
         "struct ContentMask_ScaledPixels content_mask;",
         "struct Hsla color;",
         "struct Bounds_ScaledPixels shape_bounds;",
         "struct Corners_ScaledPixels shape_corner_radii;",
         "PaddedBool32 inset;",
         "uint32_t pad;",
      ],
      &[
         (b"order", 0),
         (b"blur_radius", 4),
         (b"bounds", 8),
         (b"corner_radii", 24),
         (b"content_mask", 40),
         (b"color", 56),
         (b"shape_bounds", 72),
         (b"shape_corner_radii", 88),
         (b"inset", 104),
         (b"pad", 108),
      ],
   )
}

fn layout_confirmed(
   ix: &Index<'_>,
   header: &[u8],
   entry: &[u8],
   wgsl: &[&str],
   metal: &[&str],
   reflected: &[(&[u8], u32)],
) -> bool {
   let source = ix.text(header).into_iter().any(|addr| {
      let Some(bytes) = ix.image.read(addr, 0x400) else {
         return false;
      };
      let text = String::from_utf8_lossy(bytes);
      let Some(end) = text.find('}') else {
         return false;
      };
      let fields = text[..end]
         .lines()
         .skip(1)
         .map(|line| {
            line
               .split("//")
               .next()
               .unwrap_or_default()
               .trim()
               .trim_end_matches(',')
         })
         .filter(|line| !line.is_empty())
         .collect::<Vec<_>>();
      fields == wgsl || fields == metal
   });
   let offsets = reflected.iter().map(|&(_, offset)| offset).collect::<Vec<_>>();
   source
      || reflects_layout(ix, reflected)
      || super::metallib::reflects(ix.image, reflected)
      || super::spirv::reflects(ix.image, entry, &offsets)
}

fn reflects_layout(ix: &Index<'_>, fields: &[(&[u8], u32)]) -> bool {
   let word = |bytes: &[u8], at: usize| -> Option<u32> {
      Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
   };
   ix.text(b"RDEF").into_iter().any(|tag| {
      let Some(size) = ix
         .image
         .read(tag + 4, 4)
         .and_then(|bytes| word(bytes, 0))
         .and_then(|size| usize::try_from(size).ok())
         .filter(|&size| size <= 0x1_0000)
      else {
         return false;
      };
      let Some(chunk) = ix.image.read(tag + 8, size) else {
         return false;
      };
      let name = |at: u32| -> Option<&[u8]> {
         let rest = chunk.get(usize::try_from(at).ok()?..)?;
         Some(&rest[..rest.iter().position(|&b| b == 0)?])
      };
      (0..chunk.len()).step_by(4).any(|start| {
         fields.iter().enumerate().all(|(i, &(want, offset))| {
            let at = start + 12 * i;
            word(chunk, at).and_then(name) == Some(want) && word(chunk, at + 8) == Some(offset)
         })
      })
   })
}

fn has_x64_quad_stride(code: &[u8], ip: u64) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };

   let mut decoder = Decoder::with_ip(64, code, ip, DecoderOptions::NONE);
   let mut mul5_dst: Option<(Register, u8)> = None;
   let mut shl5_dst: Option<(Register, u8)> = None;
   while decoder.can_decode() {
      let ins = decoder.decode();
      match ins.mnemonic() {
         Mnemonic::Imul
            if ins.op_count() == 3
               && matches!(
                  ins.op2_kind(),
                  OpKind::Immediate8to64 | OpKind::Immediate32to64 | OpKind::Immediate32
               )
               && ins.immediate(2) == 160 =>
         {
            return true;
         },
         Mnemonic::Lea
            if ins.memory_index_scale() == 4
               && ins.memory_base() != Register::None
               && ins.memory_base() == ins.memory_index()
               && ins.memory_displacement64() == 0 =>
         {
            if shl5_dst.is_some_and(|(reg, _)| ins.memory_base() == reg) {
               return true;
            }
            mul5_dst = Some((ins.op0_register(), 3));
            shl5_dst = None;
            continue;
         },
         Mnemonic::Shl if ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 5 => {
            let dst = ins.op0_register();
            if mul5_dst.is_some_and(|(reg, _)| dst == reg) {
               return true;
            }
            shl5_dst = Some((dst, 3));
            mul5_dst = None;
            continue;
         },
         _ => {},
      }
      if let Some((reg, rem)) = mul5_dst {
         mul5_dst = (rem > 1).then_some((reg, rem - 1));
      }
      if let Some((reg, rem)) = shl5_dst {
         shl5_dst = (rem > 1).then_some((reg, rem - 1));
      }
   }
   false
}

fn scene_draw_metal(ix: &Index<'_>) -> Found<SceneDraw> {
   let exact_loader = |needle: &[u8], label: &str| -> Found<Func<'_>> {
      let mut funcs = Vec::new();
      for hit in ix.text(needle) {
         funcs.extend(ix.loaders(hit..hit + 1));
      }
      funcs.sort_unstable_by_key(|func| func.start);
      funcs.dedup_by_key(|func| func.start);
      one(label, &funcs)
   };

   let draw = exact_loader(b"draw() called on headless renderer", "MetalRenderer::draw")?;
   let mut candidates = vec![draw.start];
   for callee in draw.calls() {
      candidates.push(callee);
      candidates.extend(ix.func(callee).map_or_default(|func| func.calls()));
   }
   candidates.sort_unstable();
   candidates.dedup();

   let mut quad_offsets = Vec::new();
   for addr in candidates {
      let Ok(func) = ix.func(addr) else {
         continue;
      };
      if ix.isa == Isa::Aarch64 {
         quad_offsets.extend(find_arm64_quads_offset(ix, func));
         quad_offsets.extend(quads_end_offset(func));
      } else {
         quad_offsets.extend(find_x64_quads_offset(ix, &func));
      }
   }
   quad_offsets.sort_unstable();
   quad_offsets.dedup();
   let quads = one("Scene::quads offset", &quad_offsets)?;
   verify_quad_layout(ix)?;
   Ok(SceneDraw {
      draw: draw.start,
      entry: draw.start,
      clips: None,
      quads,
      shadows: None,
      layers: scene_layers(ix, &draw, quads),
   })
}

fn quads_end_offset(func: Func<'_>) -> Option<usize> {
   let steps = func.steps();
   steps.windows(4).find_map(|window| {
      let [ptr, len, size, end] = window else {
         return None;
      };
      let (
         Op::Load {
            reg: ptr_reg,
            base,
            offset,
            size: 8,
         },
         Op::Load {
            reg: len_reg,
            base: len_base,
            offset: len_offset,
            size: 8,
         },
         Op::Imm {
            reg: size_reg,
            value: 160,
         },
         Native::Arm64(Insn::Other(word)),
      ) = (ptr.op, len.op, size.op, end.native)
      else {
         return None;
      };
      let field = |shift: u32| ((word >> shift) & 0x1F) as Reg;
      (word & 0xFFE0_8000 == 0x9B00_0000
         && len_base == base
         && len_offset == offset + 8
         && field(5) == len_reg
         && field(16) == size_reg
         && field(10) == ptr_reg)
         .then(|| usize::try_from(offset).ok()?.checked_sub(8))
         .flatten()
   })
}

fn find_x64_quads_offset(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Instruction,
      Mnemonic,
      OpKind,
      Register,
   };
   const NEAR: usize = 24;
   const AFTER: usize = 8;
   let code = ix.image.read(func.start, func.end - func.start)?;
   let insns = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect::<Vec<Instruction>>();
   let field = |insn: &Instruction| {
      (insn.op_count() == 2
         && insn.op1_kind() == OpKind::Memory
         && insn.memory_index() == Register::None
         && insn.memory_base().is_gpr64()
         && insn.memory_base() != Register::RSP
         && insn.memory_base() != Register::RBP)
         .then(|| (insn.memory_base(), insn.memory_displacement64()))
   };
   let full = |reg: Register| reg.full_register();
   let scaled = |insn: &Instruction, partial: Option<Register>| -> (Option<Register>, bool) {
      match insn.mnemonic() {
         Mnemonic::Imul if insn.op_count() == 3 && insn.immediate(2) == 160 => {
            (Some(full(insn.op0_register())), true)
         },
         Mnemonic::Lea
            if insn.memory_index_scale() == 4
               && insn.memory_base() == insn.memory_index()
               && insn.memory_displacement64() == 0 =>
         {
            let done = partial == Some(full(insn.memory_base()));
            (Some(full(insn.op0_register())), done)
         },
         Mnemonic::Shl if insn.op1_kind() == OpKind::Immediate8 && insn.immediate8() == 5 => {
            let reg = full(insn.op0_register());
            (Some(reg), partial == Some(reg))
         },
         _ => (partial, false),
      }
   };
   let mut found = Vec::new();
   for (at, load) in insns.iter().enumerate() {
      if load.mnemonic() != Mnemonic::Mov || load.op0_kind() != OpKind::Register {
         continue;
      }
      let Some((base, disp)) = field(load) else {
         continue;
      };
      let ptr = full(load.op0_register());
      let Some(quads) = disp.checked_sub(8).and_then(|at| usize::try_from(at).ok()) else {
         continue;
      };
      let Some(len) = disp.checked_add(8) else {
         continue;
      };
      let near = &insns[at.saturating_sub(NEAR)..(at + NEAR).min(insns.len())];
      if !near.iter().any(|insn| field(insn) == Some((base, len))) {
         continue;
      }
      let mut partial = None;
      let mut stride = None;
      for insn in insns.iter().skip(at + 1).take(AFTER) {
         let adds = |reg: Register| {
            let pair = match insn.mnemonic() {
               Mnemonic::Lea
                  if insn.memory_index_scale() == 1 && insn.memory_displacement64() == 0 =>
               {
                  [insn.memory_base(), insn.memory_index()]
               },
               Mnemonic::Add if insn.op1_kind() == OpKind::Register => {
                  [full(insn.op0_register()), full(insn.op1_register())]
               },
               _ => return false,
            };
            pair == [ptr, reg] || pair == [reg, ptr]
         };
         if stride.is_some_and(adds) {
            found.push(quads);
            break;
         }
         let (next, done) = scaled(insn, partial);
         partial = next;
         if done {
            stride = next;
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   let [quads] = found[..] else {
      return None;
   };
   Some(quads)
}

fn dx_quad_upload(ix: &Index<'_>, func: &Func<'_>, quads: usize) -> bool {
   const NEAR: usize = 8;
   const QUAD: u32 = 160;
   if ix.image.format != Format::Pe {
      return false;
   }
   let Some(bytes) = ix.image.read(func.start, func.end - func.start) else {
      return false;
   };
   let words = bytes
      .as_chunks::<4>()
      .0
      .iter()
      .map(|&chunk| u32::from_le_bytes(chunk))
      .collect::<Vec<_>>();
   let imm12 = |word: u32| ((word >> 10) & 0xFFF) as usize;
   let base = |word: u32| (word >> 5) & 0x1F;
   let sized = words
      .iter()
      .any(|&word| word & 0x7FFF_FFE0 == (0x5280_0000 | QUAD << 5));
   sized
      && words.iter().enumerate().any(|(at, &len)| {
         len & 0xFFC0_0000 == 0xF940_0000
            && imm12(len) * 8 == quads + 0x10
            && words[at.saturating_sub(NEAR)..(at + NEAR).min(words.len())]
               .iter()
               .any(|&add| {
                  add & 0xFFC0_0000 == 0x9100_0000 && base(add) == base(len) && imm12(add) == quads
               })
      })
}

fn find_arm64_quads_offset(ix: &Index<'_>, func: Func<'_>) -> Option<usize> {
   let bytes = ix.image.read(func.start, func.end - func.start)?;
   let words = bytes
      .as_chunks::<4>()
      .0
      .iter()
      .map(|&chunk| u32::from_le_bytes(chunk))
      .collect::<Vec<_>>();
   for (i, &ldr_ptr) in words.iter().enumerate() {
      if (ldr_ptr & 0xFFC0_0000) != 0xF940_0000 {
         continue;
      }
      let base = (ldr_ptr >> 5) & 0x1F;
      let off_ptr = (((ldr_ptr >> 10) & 0xFFF) as usize) * 8;
      if off_ptr < 8 {
         continue;
      }
      let tail = &words[i + 1..(i + 9).min(words.len())];
      let Some((j, &ldr_len)) = tail.iter().enumerate().find(|&(_, &w)| {
         (w & 0xFFC0_0000) == 0xF940_0000
            && ((w >> 5) & 0x1F) == base
            && (((w >> 10) & 0xFFF) as usize) * 8 == off_ptr + 8
      }) else {
         continue;
      };
      let len_reg = ldr_len & 0x1F;
      let after_len = &tail[j + 1..];
      let want_mul5 = 0x8B00_0800 | (len_reg << 16) | (len_reg << 5) | len_reg;
      let Some((k, _)) = after_len.iter().enumerate().find(|&(_, &w)| w == want_mul5) else {
         continue;
      };
      let want_shl5_mask = 0xD37B_E800 | (len_reg << 5);
      if after_len[k + 1..]
         .iter()
         .any(|&w| (w & 0xFFFF_FFE0) == want_shl5_mask)
      {
         return Some(off_ptr - 8);
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use super::{
      SceneLayers,
      layers_in,
   };

   const LAYERS: [u8; 18] = [
      0x4C, 0x8B, 0x87, 0xA0, 0x08, 0x00, 0x00, 0x4C, 0x69, 0x8F, 0xA8, 0x08, 0x00, 0x00, 0xC8, 0x09, 0x00, 0x00,
   ];

   #[test]
   fn layer_list_comes_from_its_length_times_the_scene_size() {
      let expected = SceneLayers {
         list: 0x898,
         size: 0x9C8,
      };
      assert_eq!(layers_in(&LAYERS, 0), Some(expected));
      assert_eq!(layers_in(&LAYERS.repeat(2), 0), Some(expected));
   }

   #[test]
   fn unclear_layer_lists_are_not_used() {
      let mut other = LAYERS;
      other[10] = 0x90;
      assert_eq!(layers_in(&[LAYERS, other].concat(), 0), None);
      let mut outside = LAYERS;
      outside[11] = 0x10;
      assert_eq!(layers_in(&outside, 0), None);
      assert_eq!(layers_in(&LAYERS[..7], 0), None);
   }
}
