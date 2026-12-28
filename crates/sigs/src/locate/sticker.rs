use std::collections::BTreeSet;

use phoenix_hook::arm64::Insn;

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
   },
   locate::CodePatch,
   pick::Pick,
};

const NO_SELECT: isize = 0x5A;

#[derive(Clone, Copy)]
struct Picker {
   source:       &'static str,
   needs_nitro:  isize,
   exits_on_set: bool,
}

const PICKERS: [Picker; 3] = [
   Picker {
      source:       "sticker_picker.rs",
      needs_nitro:  0x58,
      exits_on_set: true,
   },
   Picker {
      source:       "expression-picker-view/src/sticker.rs",
      needs_nitro:  0x58,
      exits_on_set: true,
   },
   Picker {
      source:       "expression_picker_refresh/search.rs",
      needs_nitro:  0x60,
      exits_on_set: false,
   },
];

pub fn sticker_send(ix: &Index<'_>) -> Found<usize> {
   const SPAN: &[u8] = b"::chat_send_sticker_now::{{closure}}";
   let mut func = ix.literal(SPAN).one("sticker send span")?;
   for caller in ["sticker send update", "sticker send"] {
      func = func.callers().one(caller)?;
   }
   Ok(func.start)
}

pub fn sticker_queue(ix: &Index<'_>) -> Found<usize> {
   let send = sticker_send(ix)?;
   let pick = ix.func(send)?.callers().one("sticker pick")?;
   ix.funcs(pick.calls().into_iter().filter(|&callee| callee != send))
      .filter(|func| func.callers().len() == 1)
      .one("sticker queue")
      .map(|func| func.start)
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PickerClose {
   pub field:  isize,
   pub none:   u64,
   pub drop:   usize,
   pub notify: usize,
}

const PICKER_HEAD: usize = 64;

pub fn picker_close(ix: &Index<'_>) -> Found<PickerClose> {
   let send = sticker_send(ix)?;
   let pick = ix.func(send)?.callers().one("sticker pick")?;
   let steps = ix.func(send)?.steps();
   let isa = ix.isa;
   let arg0 = isa.arg(0).ok_or("no argument registers")?;
   let head = &steps[..steps.len().min(PICKER_HEAD)];
   let (field, none) = head
      .iter()
      .find_map(|step| {
         match step.op {
            Op::CmpMem {
               offset,
               size: 4,
               value,
               ..
            } if offset >= 0x100 && value <= 4 => Some((offset, value)),
            _ => None,
         }
      })
      .ok_or("the sticker send tests no picker field")?;
   let drop = head
      .iter()
      .enumerate()
      .find_map(|(at, step)| {
         let Op::Offset { reg, offset, .. } = step.op else {
            return None;
         };
         if offset != field {
            return None;
         }
         let mut held = reg;
         head[at + 1..].iter().take(3).find_map(|next| {
            match next.op {
               Op::Call(drop) if held == arg0 => Some(Some(drop)),
               Op::Move { dst, src } if dst == arg0 && src == held => {
                  held = arg0;
                  None
               },
               _ if next.writes & 1 << arg0 != 0 => Some(None),
               _ => None,
            }
         })?
      })
      .ok_or("the sticker send drops no picker")?;
   let cleared = head.iter().any(|step| {
      matches!(step.op, Op::Store { value: Value::Imm(imm), offset, size: 8, .. } if offset == field && imm == none)
   });
   if !cleared {
      return Err(format!(
         "the sticker send never clears the picker at {field:#x}"
      ));
   }
   let notify = notify_call(ix, &pick.steps()).ok_or("the sticker pick notifies no view")?;
   Ok(PickerClose {
      field,
      none,
      drop,
      notify,
   })
}

fn notify_call(ix: &Index<'_>, steps: &[Step]) -> Option<usize> {
   let isa = ix.isa;
   let (arg0, arg1, arg2) = (isa.arg(0)?, isa.arg(1)?, isa.arg(2)?);
   let mut found = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      let Op::Call(target) = step.op else {
         continue;
      };
      let before = &steps[at.saturating_sub(6)..at];
      let load = |reg: Reg, want: isize, size: u8| {
         before.iter().rev().find_map(|step| {
            match step.op {
               Op::Load {
                  reg: dst,
                  base,
                  offset,
                  size: got,
               } if dst == reg => (offset == want && got == size).then_some(base),
               _ if step.writes & 1 << reg != 0 => Some(u8::MAX),
               _ => None,
            }
         })
      };
      if let (Some(a), Some(b), Some(c)) = (load(arg0, 0, 8), load(arg1, 8, 4), load(arg2, 0xC, 4))
         && a == b
         && b == c
         && a != u8::MAX
         && !found.contains(&target)
      {
         found.push(target);
      }
   }
   match found[..] {
      [only] => Some(only),
      _ => None,
   }
}

const LOCK_IDS: [&[u8]; 3] = [
   b"sticker-locked",
   b"sticker-lock-badge",
   b"sticker-lock-icon",
];
const RAIL_ITEM: &[u8] = b"sticker-rail-item";
const LOCK_HEAD: usize = 12;
const LOCK_ICON_MIN: u64 = 0x1_0000;

pub fn lock_badges(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("only x86-64 builds are supported".to_owned());
   }
   let mut starts = BTreeSet::new();
   let mut icons = BTreeSet::new();
   for id in LOCK_IDS {
      for hit in ix.text(id) {
         for func in ix.loaders(hit..hit + 1).iter() {
            if lock_gate(ix, func).is_some() {
               starts.insert(func.start);
               icons.extend(stored_icons(func));
            }
         }
      }
   }
   if starts.is_empty() {
      return Err("no sticker lock badge".to_owned());
   }
   for hit in ix.text(RAIL_ITEM) {
      for rail in ix.loaders(hit..hit + 1).iter() {
         for callee in rail.calls() {
            if let Ok(func) = ix.func(callee)
               && lock_gate(ix, &func).is_some()
               && stored_icons(&func).iter().any(|icon| icons.contains(icon))
            {
               starts.insert(func.start);
            }
         }
      }
   }
   let mut patches = starts
      .into_iter()
      .map(|start| {
         let func = ix.func(start)?;
         let branch = lock_gate(ix, &func).ok_or_else(|| format!("{start:#x} has no lock gate"))?;
         x86_jump(ix, branch)
      })
      .collect::<Found<Vec<_>>>()?;
   patches.push(pack_lock(ix, &icons)?);
   Ok(patches)
}

const ICON_PATH: &[u8] = b"\x06icons/\xC0\0";
const CLOSURE_CALL: usize = 5;
const MOST_CALLS: usize = 8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ServerIcons {
   pub rail:     usize,
   pub header:   usize,
   pub from_str: usize,
}

pub fn server_icons(ix: &Index<'_>) -> Found<ServerIcons> {
   let address = ix.literal(ICON_PATH).one("server icon address")?;
   let builders = address
      .callers()
      .iter()
      .filter_map(|func| {
         let calls = func.calls();
         let at = calls.iter().position(|&callee| callee == address.start)?;
         let from_str = *calls.get(at + 1)?;
         let once = calls.iter().filter(|&&callee| callee == from_str).count() == 1;
         (once && (at + 3..=MOST_CALLS).contains(&calls.len())).then_some((*func, calls, from_str))
      })
      .collect::<Vec<_>>();
   let width = ix.image.pointer_width;
   let mut found = Vec::new();
   for (rail, calls, from_str) in &builders {
      let tables = ix
         .image
         .pointers_to(rail.start)
         .into_iter()
         .filter_map(|slot| slot.checked_sub(CLOSURE_CALL * width))
         .collect::<Vec<_>>();
      for (header, ..) in builders.iter().filter(|(_, same, _)| same == calls) {
         let Ok(prepare) = header.callers().one("sticker pack header") else {
            continue;
         };
         let picks = tables.iter().any(|&table| {
            ix.loaders(table..table + 1)
               .iter()
               .any(|func| func.start == prepare.start)
         });
         if picks {
            found.push(ServerIcons {
               rail:     rail.start,
               header:   header.start,
               from_str: *from_str,
            });
         }
      }
   }
   match found[..] {
      [only] => Ok(only),
      _ => {
         Err(format!(
            "of {} server icon addresses, {found:x?} belong to the sticker picker",
            builders.len()
         ))
      },
   }
}

const STICKER_GRID: &[u8] = b"sticker-guild-upsell";

fn pack_lock(ix: &Index<'_>, icons: &BTreeSet<u64>) -> Found<CodePatch> {
   let mut sites = BTreeSet::new();
   for hit in ix.text(STICKER_GRID) {
      for grid in ix.loaders(hit..hit + 1).iter() {
         for (site, callee) in grid.calls_at() {
            if !patchable_call(ix, site) {
               continue;
            }
            let Ok(func) = ix.func(callee) else {
               continue;
            };
            if lock_gate(ix, &func).is_none()
               && func.callers().len() > 1
               && stored_icons(&func).iter().any(|icon| icons.contains(icon))
            {
               sites.insert((site, callee));
            }
         }
      }
   }
   let [(site, header)] = sites.into_iter().collect::<Vec<_>>()[..] else {
      return Err(
         "the sticker pack lock is not called exactly once from the sticker grid".to_owned(),
      );
   };
   let empty = ix
      .func(header)?
      .steps()
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Call(target) => Some(target),
            _ => None,
         }
      })
      .ok_or("the sticker pack lock builds no element")?;
   call_to(ix, site, empty)
}

fn patchable_call(ix: &Index<'_>, site: usize) -> bool {
   matches!(ix.image.read(site, 2), Some(&[0xE8, _] | &[0xFF, 0x15]))
}

fn call_to(ix: &Index<'_>, site: usize, target: usize) -> Found<CodePatch> {
   match ix.image.read(site, 2) {
      Some(&[0xE8, _]) => {
         let rel = i32::try_from(target as i64 - (site as i64 + 5))
            .map_err(|_| format!("{target:#x} is out of reach of {site:#x}"))?;
         CodePatch::at(ix, site + 1, &rel.to_le_bytes())
      },
      Some(&[0xFF, 0x15]) => {
         let rel = ix
            .image
            .pointers_to(target)
            .into_iter()
            .filter(|&slot| {
               ix.image
                  .segments
                  .iter()
                  .any(|segment| segment.writable && segment.contains(slot))
            })
            .find_map(|slot| i32::try_from(slot as i64 - (site as i64 + 6)).ok())
            .ok_or_else(|| format!("no pointer to {target:#x} is in reach of {site:#x}"))?;
         CodePatch::at(ix, site + 2, &rel.to_le_bytes())
      },
      _ => Err(format!("{site:#x} is no call")),
   }
}

fn lock_gate(ix: &Index<'_>, func: &Func<'_>) -> Option<Step> {
   let steps = func.steps();
   let head = &steps[..steps.len().min(LOCK_HEAD)];
   let at = head.iter().position(|step| {
      matches!(step.op, Op::CmpMem {
         offset: 0,
         size: 1,
         value: 0 | 1,
         ..
      })
   })?;
   let Op::CmpMem { base, value, .. } = head[at].op else {
      return None;
   };
   let args = [ix.isa.arg(1)?, ix.isa.arg(2)?];
   let branch = *head.get(at + 1)?;
   (args.contains(&base) && matches!(branch.op, Op::Branch(_)) && skips_on(branch, value))
      .then_some(branch)
}

fn skips_on(branch: Step, value: u64) -> bool {
   match branch.native {
      #[cfg(desktop_locators)]
      Native::X86(mnemonic) => {
         use iced_x86::Mnemonic;
         mnemonic
            == if value == 0 {
               Mnemonic::Je
            } else {
               Mnemonic::Jne
            }
      },
      _ => false,
   }
}

fn stored_icons(func: &Func<'_>) -> Vec<u64> {
   func
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Imm(imm),
               size: 4,
               ..
            } if imm >= LOCK_ICON_MIN && imm < 1 << 20 => Some(imm),
            _ => None,
         }
      })
      .collect()
}

fn is_near_jump(ix: &Index<'_>, branch: Step) -> Found<bool> {
   match ix.image.read(branch.at, 2) {
      Some(&[0x0F, 0x80..=0x8F]) => Ok(true),
      Some(&[0x70..=0x7F, _]) => Ok(false),
      _ => Err(format!("{:#x} is no conditional jump", branch.at)),
   }
}

fn x86_jump(ix: &Index<'_>, branch: Step) -> Found<CodePatch> {
   if is_near_jump(ix, branch)? {
      CodePatch::at(ix, branch.at, &[0x90, 0xE9])
   } else {
      CodePatch::at(ix, branch.at, &[0xEB])
   }
}

pub fn locked_gates(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   let mut seen = BTreeSet::new();
   let mut patches = Vec::new();
   for picker in PICKERS {
      let mut found = Vec::new();
      for func in ix.source(picker.source) {
         for start in std::iter::once(func.start).chain(func.calls()) {
            if seen.insert(start)
               && let Ok(press) = ix.func(start)
               && let Some(gates) = gates(ix, &press, picker)
            {
               found.push(gates);
            }
         }
      }
      if found.len() > 1 {
         return Err(format!(
            "sticker gates in {} matched {} times",
            picker.source,
            found.len()
         ));
      }
      for [needs_nitro, no_select] in found {
         patches.push(always(ix, needs_nitro)?);
         patches.push(if picker.exits_on_set {
            never(ix, no_select)?
         } else {
            always(ix, no_select)?
         });
      }
   }
   if patches.is_empty() {
      return Err("no sticker picker gates".into());
   }
   Ok(patches)
}

fn always(ix: &Index<'_>, branch: Step) -> Found<CodePatch> {
   let Op::Branch(target) = branch.op else {
      return Err(format!("{:#x} is no branch", branch.at));
   };
   match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => x86_cond(ix, branch, 0x1),
      Isa::Aarch64 => {
         CodePatch::at(
            ix,
            branch.at,
            &crate::locate::arm64_b(branch.at, target)?.to_le_bytes(),
         )
      },
      Isa::Thumb2 => Err("Desktop Phoenix has no Thumb-2 build".into()),
   }
}

fn never(ix: &Index<'_>, branch: Step) -> Found<CodePatch> {
   match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => x86_cond(ix, branch, 0x0),
      Isa::Aarch64 => CodePatch::at(ix, branch.at, &ARM64_NOP.to_le_bytes()),
      Isa::Thumb2 => Err("Desktop Phoenix has no Thumb-2 build".into()),
   }
}

const ARM64_NOP: u32 = 0xD503_201F;

struct FlagTest {
   branch: Step,
   target: usize,
   held:   Option<Reg>,
}

impl FlagTest {
   fn first(steps: &[Step], flag: isize, reach: usize) -> Option<Self> {
      let (read, after) = steps.split_first()?;
      let (held, branch) = match read.op {
         Op::CmpMem {
            offset,
            size: 1,
            value: 0,
            ..
         } if offset == flag => (None, after.first()?),
         Op::Load {
            reg,
            offset,
            size: 1,
            ..
         } if offset == flag => {
            let is_over = |step: &&Step| {
               let leaves = matches!(step.op, Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Ret);
               leaves || step.sets(reg)
            };
            (Some(reg), after.iter().take(reach).find(is_over)?)
         },
         _ => return None,
      };
      let Op::Branch(target) = branch.op else {
         return None;
      };
      Some(Self {
         branch: *branch,
         target,
         held,
      })
   }

   const fn branches_if(&self, set: bool) -> bool {
      match (self.branch.native, self.held) {
         #[cfg(desktop_locators)]
         (Native::X86(iced_x86::Mnemonic::Jne), None) => set,
         #[cfg(desktop_locators)]
         (Native::X86(iced_x86::Mnemonic::Je), None) => !set,
         (
            Native::Arm64(Insn::Tbz {
               rt,
               bit: 0,
               nonzero,
               ..
            }),
            Some(reg),
         ) => rt == reg && nonzero == set,
         _ => false,
      }
   }
}

fn gates(ix: &Index<'_>, press: &Func<'_>, picker: Picker) -> Option<[Step; 2]> {
   let steps = press.steps();
   let reach = if ix.image.has_function_starts() { 1 } else { 2 };
   let spills = |step: &&Step| matches!(step.op, Op::Store { base, .. } if base == ix.isa.sp());
   (0..steps.len()).find_map(|at| {
      let nitro = FlagTest::first(&steps[at..], picker.needs_nitro, reach)?;
      let shown = steps.iter().skip_while(|step| step.at != nitro.target);
      let shown = shown.skip_while(spills).copied().collect::<Vec<_>>();
      let select = FlagTest::first(&shown, NO_SELECT, reach)?;
      let fits = nitro.branches_if(false) && select.branches_if(picker.exits_on_set);
      fits.then_some([nitro.branch, select.branch])
   })
}

#[cfg(desktop_locators)]
fn x86_cond(ix: &Index<'_>, branch: Step, cond: u8) -> Found<CodePatch> {
   if is_near_jump(ix, branch)? {
      CodePatch::at(ix, branch.at + 1, &[0x80 | cond])
   } else {
      CodePatch::at(ix, branch.at, &[0x70 | cond])
   }
}

const FLOATING_UPSELL: &[u8] = b"upsell.floating.root";
const ROW_BODY: &[u8] = b"sticker-row-body";
const ROW_CELLS: &[u8] = b"sticker-row-cells";
const STICKER_FLOATING: &[u8] = b"sticker-floating";
const SECTION_HEADER: &[u8] = b"section-header";
const UPSELL_HEAD: usize = 12;
const GLOW_REACH: usize = 10;

pub fn picker_upsells(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("only x86-64 builds are supported".to_owned());
   }
   let banner = loaded_once(
      ix,
      &[FLOATING_UPSELL, STICKER_FLOATING],
      "the sticker upsell banner",
   )?;
   let steps = banner.steps();
   let head = &steps[..steps.len().min(UPSELL_HEAD)];
   let skip = head
      .windows(2)
      .find_map(|pair| (is_test(pair[0]) && is_je(pair[1])).then_some(pair[1]))
      .ok_or("the sticker upsell banner is drawn without a check")?;
   let row = loaded_once(ix, &[ROW_BODY, ROW_CELLS], "the sticker row")?;
   let (glow, paint) =
      row_glow(ix, &row.steps()).ok_or("the sticker row draws no locked background")?;
   let mut patches = vec![x86_jump(ix, skip)?, x86_jump(ix, glow)?];
   patches.push(header_color(ix)?);
   patches.extend(frame_glows(ix, paint)?);
   Ok(patches)
}

fn sticker_grids<'ix>(ix: &'ix Index<'_>) -> Vec<Func<'ix>> {
   let headers = ix.text(SECTION_HEADER);
   let mut grids: Vec<Func<'ix>> = Vec::new();
   for hit in ix.text(STICKER_GRID) {
      for grid in ix.loaders(hit..hit + 1).iter() {
         let loads_header = grid
            .steps()
            .iter()
            .any(|step| matches!(step.op, Op::Addr { target, .. } if headers.contains(&target)));
         if loads_header
            && !grids.iter().any(|seen| seen.start == grid.start)
            && let Ok(func) = ix.func(grid.start)
         {
            grids.push(func);
         }
      }
   }
   grids
}

fn frame_glows(ix: &Index<'_>, paint: usize) -> Found<Vec<CodePatch>> {
   let identity = identity(ix)?;
   let mut sites = BTreeSet::new();
   for grid in sticker_grids(ix) {
      let mut owners = vec![grid.start];
      for callee in grid.calls() {
         if callee != paint
            && let Ok(func) = ix.func(callee)
            && func
               .callers()
               .iter()
               .all(|caller| caller.start == grid.start)
         {
            owners.push(callee);
         }
      }
      for owner in owners {
         for (site, callee) in ix.func(owner)?.calls_at() {
            if callee == paint && patchable_call(ix, site) {
               sites.insert(site);
            }
         }
      }
   }
   if sites.is_empty() {
      return Err("the sticker grid paints no locked frame".to_owned());
   }
   sites
      .into_iter()
      .map(|site| call_to(ix, site, identity))
      .collect()
}

fn identity(ix: &Index<'_>) -> Found<usize> {
   let arg0 = ix.isa.arg(0).ok_or("no argument registers")?;
   if arg0 >= 8 {
      return Err("the first argument has no short move".to_owned());
   }
   let needle = [0x48, 0x89, 0xC0 | arg0 << 3, 0xC3];
   ix.image
      .find_bytes_iter(&needle)
      .find(|&start| {
         ix.image.is_code(start)
            && (ix.image.read(start.wrapping_sub(1), 1) == Some(&[0xCC][..])
               || ix.function(start).is_some_and(|func| func.start == start))
      })
      .ok_or_else(|| "no function hands back its first argument".to_owned())
}

fn loaded_once<'ix>(ix: &'ix Index<'_>, texts: &[&[u8]], what: &str) -> Found<Func<'ix>> {
   let loads = |func: &Func<'_>, text: &[u8]| {
      ix.text(text).into_iter().any(|hit| {
         ix.loaders(hit..hit + 1)
            .iter()
            .any(|loader| loader.start == func.start)
      })
   };
   let [first, rest @ ..] = texts else {
      return Err(format!("{what} has no text to look for"));
   };
   let mut found: Vec<Func<'ix>> = Vec::new();
   for hit in ix.text(first) {
      for func in ix.loaders(hit..hit + 1).iter() {
         if !found.iter().any(|seen| seen.start == func.start)
            && rest.iter().all(|text| loads(func, text))
         {
            found.push(ix.func(func.start)?);
         }
      }
   }
   match found.len() {
      1 => Ok(found.remove(0)),
      count => Err(format!("{what} is loaded by {count} functions")),
   }
}

fn row_glow(ix: &Index<'_>, steps: &[Step]) -> Option<(Step, usize)> {
   let mut found = Vec::new();
   for (at, pair) in steps.windows(2).enumerate() {
      let Op::Branch(target) = pair[1].op else {
         continue;
      };
      if !is_test(pair[0]) || !is_je(pair[1]) || target <= pair[1].at {
         continue;
      }
      let skipped = steps[at + 2..]
         .iter()
         .take_while(|step| step.at < target)
         .collect::<Vec<_>>();
      let calls = skipped.iter().filter_map(|step| step.op.callee());
      if skipped.len() <= GLOW_REACH
         && let Some(callee) = calls.lone()
         && ix.func(callee).is_ok_and(|func| func.callers().len() > 2)
      {
         found.push((pair[1], callee));
      }
   }
   match found[..] {
      [only] => Some(only),
      _ => None,
   }
}

fn header_color(ix: &Index<'_>) -> Found<CodePatch> {
   let headers = ix.text(SECTION_HEADER);
   let mut found = Vec::new();
   for grid in sticker_grids(ix) {
      let steps = grid.steps();
      let Some(start) = steps
         .iter()
         .position(|step| matches!(step.op, Op::Addr { target, .. } if headers.contains(&target)))
      else {
         continue;
      };
      let branch = steps[start..].windows(2).find_map(|pair| {
         match pair[0].op {
            Op::CmpMem {
               size: 1, value: 0, ..
            } if is_jne(pair[1]) => Some(pair[1]),
            _ => None,
         }
      });
      if let Some(branch) = branch
         && !found.iter().any(|seen: &Step| seen.at == branch.at)
      {
         found.push(branch);
      }
   }
   let [branch] = found[..] else {
      return Err(format!(
         "the locked sticker header color is checked {} times",
         found.len()
      ));
   };
   never(ix, branch)
}

fn is_test(step: Step) -> bool {
   match step.native {
      #[cfg(desktop_locators)]
      Native::X86(mnemonic) => mnemonic == iced_x86::Mnemonic::Test,
      _ => false,
   }
}

fn is_je(step: Step) -> bool {
   matches!(step.op, Op::Branch(_)) && skips_on(step, 0)
}

fn is_jne(step: Step) -> bool {
   matches!(step.op, Op::Branch(_)) && skips_on(step, 1)
}
