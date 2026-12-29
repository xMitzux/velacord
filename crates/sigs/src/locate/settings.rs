use iced_x86::{
   Mnemonic,
   Register,
};
use phoenix_hook::{
   arm64::Insn,
   image::Format,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
      Isa,
      Native,
      Op,
      Reg,
      RegSet,
      Step,
      last_write,
   },
   locate::terms::gpr,
   pick::Pick,
};

mod delete;
mod icons;
mod sidebar;

pub use delete::{
   DeleteShape,
   OptimisticDelete,
   optimistic_delete,
   optimistic_delete_of,
};
pub use sidebar::{
   Category,
   Push,
   RowClick,
   SelectedPage,
   SidebarGroup,
   SidebarRow,
   SidebarRows,
   settings_sidebar_group,
   settings_sidebar_rows,
};

const FIRST_GATED: u8 = 9;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct SettingsLabel {
   pub name:   usize,
   pub id:     LabelId,
   pub loader: usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct LabelId {
   pub whole: usize,
   pub brand: usize,
}

pub fn settings_label(ix: &CodeMap<'_>) -> Found<SettingsLabel> {
   const NAME: &[u8] = b"Phoenix";
   const NAME_DEV: &[u8] = b"Phoenix Dev";
   const PREFIX: &[u8] = b"DESKTOP_";
   const ID: &[u8] = b"PHOENIX";
   const ID_DEV: &[u8] = b"PHOENIX_DEV";
   const SIBLING: &[u8] = b"LANGUAGE_AND_TIME";
   let says = |at: usize, text: &[u8]| ix.image.read(at, text.len()) == Some(text);
   let ends = |at: usize| {
      let goes_on = |byte: &[u8]| byte[0] == b' ' || byte[0].is_ascii_lowercase();
      !ix.image.read(at, 1).is_some_and(goes_on)
   };
   let is_dev = |label: &SettingsLabel| says(label.name, NAME_DEV);
   let names_page = |label: &SettingsLabel| {
      let name = if is_dev(label) { NAME_DEV } else { NAME };
      says(label.name, name)
         && ends(label.name + name.len())
         && is_dev(label) == says(label.id.brand, ID_DEV)
   };
   let mut labels = Vec::new();
   for brand in ix.text(ID) {
      let whole = brand
         .checked_sub(PREFIX.len())
         .filter(|&id| says(id, PREFIX));
      for whole in whole.into_iter().chain([brand]) {
         let id = LabelId { whole, brand };
         for func in ix.loaders(whole..whole + 1) {
            let texts = func.loads();
            if !texts.iter().any(|&text| says(text, SIBLING)) {
               continue;
            }
            let named = texts.into_iter().map(|name| {
               SettingsLabel {
                  name,
                  id,
                  loader: func.start,
               }
            });
            labels.extend(named.filter(names_page));
         }
      }
   }
   if labels.iter().any(is_dev) {
      labels.retain(is_dev);
   }
   labels.into_iter().agreed("settings label loader")
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VisibilityGuard {
   pub cmp:   usize,
   pub len:   u8,
   pub span:  u8,
   pub first: u8,
}

impl VisibilityGuard {
   #[must_use]
   pub const fn page(&self) -> u8 {
      self.first + self.span
   }

   #[must_use]
   pub const fn imm8(&self) -> usize {
      self.cmp + self.len as usize - 1
   }

   #[must_use]
   pub const fn lowered(&self, cmp: u32) -> u32 {
      const NO_PAGE: u32 = 0xFFF;
      let span = if self.first == 0 {
         NO_PAGE
      } else {
         self.span as u32 - 1
      };
      (cmp & !(0xFFF << 10)) | (span << 10)
   }
}

pub fn settings_visibility(ix: &CodeMap<'_>) -> Found<Vec<VisibilityGuard>> {
   const FRAME: usize = 2;
   const HEAD: usize = 32;
   const PAGES: std::ops::RangeInclusive<u64> = 21..=33;
   const MOST: usize = 4;
   let gated = ix.heads(FRAME + GATE_REACH, |head| {
      let mut opening = ix.behind_frame(head).iter().take(GATE_REACH).skip(1);
      opening.any(|step| page_span(step).is_some())
   });
   let gated = gated.into_iter().filter_map(|func| {
      let head = func.head(FRAME + HEAD);
      gated_guard(ix, ix.behind_frame(&head))
   });
   let mut found = gated.collect::<Vec<_>>();
   if found.is_empty() && ix.isa == Isa::Aarch64 {
      let compares_page =
         |step: &Step| matches!(step.op, Op::Cmp { value, .. } if PAGES.contains(&value));
      let compared = ix.heads(HEAD, |head| {
         compared_page(head).is_some() && head.iter().any(compares_page)
      });
      let compared = compared
         .into_iter()
         .filter_map(|func| compared_guard(&func.steps()));
      found.extend(compared.filter(|guard| PAGES.contains(&u64::from(guard.page()))));
   }
   let spans = found.iter().map(|guard| guard.span).settled();
   if spans.len() == 1 && found.len() <= MOST {
      return Ok(found);
   }
   Err(format!(
      "no single span guards the settings pages: {found:x?}"
   ))
}

const GATE_REACH: usize = 24;

fn page_span(step: &Step) -> Option<(Reg, u8)> {
   const SPANS: std::ops::RangeInclusive<u8> = 12..=24;
   let Op::Cmp { reg, value } = step.op else {
      return None;
   };
   let span = u8::try_from(value).ok();
   Some((reg, span.filter(|span| SPANS.contains(span))?))
}

fn gated_guard(ix: &CodeMap<'_>, head: &[Step]) -> Option<VisibilityGuard> {
   const TABLE: usize = 8;
   const BEFORE: usize = 2;
   let mut compares = head.iter().enumerate().take(GATE_REACH).skip(1);
   compares.find_map(|(at, compare)| {
      let (page, span) = page_span(compare)?;
      let (branch, next) = head[at + 1..].split_first()?;
      let mut next = next.iter().take(TABLE);
      let before = &head[at.saturating_sub(BEFORE)..at];
      let from_first = (0..before.len()).any(|from| {
         subtracted(ix, &before[from]) == Some((page, u64::from(FIRST_GATED)))
            && last_write(&before[from + 1..], page).is_none()
      });
      let is_guard =
         branch.op.is_branch() && from_first && next.any(|step| step.op.address().is_some());
      is_guard.then_some(VisibilityGuard {
         cmp: compare.at,
         len: compare.len,
         span,
         first: FIRST_GATED,
      })
   })
}

fn compared_page(steps: &[Step]) -> Option<Reg> {
   let by_flag = steps
      .iter()
      .any(|step| matches!(step.native, Native::Arm64(Insn::Tbz { rt: 1, bit: 0, .. })));
   by_flag.then(|| {
      steps.iter().find_map(|step| {
         match step.native {
            Native::Arm64(Insn::Other(word)) if word & 0xFFFF_FFE0 == 0x1200_1C00 => {
               Some((word & 0x1F) as Reg)
            },
            _ => None,
         }
      })
   })?
}

fn compared_guard(steps: &[Step]) -> Option<VisibilityGuard> {
   const NE: u8 = 1;
   const FLAGS: u32 = 1;

   if steps.iter().any(|step| matches!(step.op, Op::Call(_))) {
      return None;
   }
   let page = compared_page(steps)?;
   let compared = |step: &Step| {
      match step.op {
         Op::Cmp { reg, value } if reg == page => Some(value),
         _ => None,
      }
   };
   let last = steps.iter().filter_map(compared).max()?;
   if !steps
      .iter()
      .any(|step| compared(step) == Some(u64::from(FIRST_GATED)))
   {
      return None;
   }
   let shows = |target: usize| {
      steps
         .iter()
         .any(|step| step.at == target && matches!(step.op, Op::Imm { value: 1, .. }))
   };
   let reads_flag = |step: &Step| {
      let Native::Arm64(Insn::Other(word)) = step.native else {
         return false;
      };
      word & 0xFFC0_0000 == 0xD340_0000
         && (word >> 5) & 0x1F == FLAGS
         && (word >> 16) & 0x3F == (word >> 10) & 0x3F
   };
   let guards = steps
      .windows(3)
      .filter(|window| {
         compared(&window[0]) == Some(last)
            && matches!(window[1].native, Native::Arm64(Insn::BCond { cond: NE, target }) if shows(target))
            && reads_flag(&window[2])
      })
      .collect::<Vec<_>>();
   let [guard] = guards[..] else {
      return None;
   };
   Some(VisibilityGuard {
      cmp:   guard[0].at,
      len:   guard[0].len,
      span:  u8::try_from(last).ok()?,
      first: 0,
   })
}

fn subtracted(ix: &CodeMap<'_>, step: &Step) -> Option<(Reg, u64)> {
   match step.native {
      Native::X86(Mnemonic::Lea) => {
         let insn = ix.x86(step)?;
         let into = insn.op0_register();
         let by = insn.memory_displacement64().cast_signed();
         let is_plain = into.is_gpr32() && insn.memory_index() == Register::None;
         (is_plain && by < 0).then_some((gpr(into)?, by.unsigned_abs()))
      },
      Native::Arm64(Insn::Other(word)) if word & 0xFFC0_0000 == 0x5100_0000 => {
         let into = Reg::try_from(word & 0x1F).ok()?;
         Some((into, u64::from(word >> 10 & 0xFFF)))
      },
      _ => None,
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Section {
   pub draw:    usize,
   pub page_at: usize,
   pub args:    SectionArgs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SectionArgs {
   Direct,
   Captured,
}

fn active_page(ix: &CodeMap<'_>, steps: &[Step], this: Reg) -> Option<usize> {
   const PAGES: std::ops::Range<isize> = 0x100..0x2000;
   let held = RegSet::along(ix.isa, steps, this);
   steps.iter().zip(held).find_map(|(step, held)| {
      let loaded = step.op.load().map(|(_, from)| from);
      let page = loaded.or_else(|| Some(step.op.compares()?.0))?;
      let is_page = page.size == 1 && held.has(page.base) && PAGES.contains(&page.disp);
      page.field().filter(|_| is_page)
   })
}

fn word_loads(ix: &CodeMap<'_>, steps: &[Step], from: Reg) -> Vec<(isize, usize, Reg)> {
   let held = RegSet::along(ix.isa, steps, from);
   let loads = steps
      .iter()
      .zip(held)
      .enumerate()
      .filter_map(|(at, (step, held))| {
         let (reg, from) = step.op.loads_word()?;
         held.has(from.base).then_some((from.disp, at + 1, reg))
      });
   loads.collect()
}

fn captured_page(ix: &CodeMap<'_>, steps: &[Step]) -> Option<usize> {
   const WORD: isize = size_of::<usize>() as isize;

   let fields = word_loads(ix, steps, ix.isa.slot_arg(1)?);
   let field = |index: isize| {
      fields
         .iter()
         .find(|&&(disp, ..)| disp == index * WORD)
         .map(|&(_, at, reg)| (at, reg))
   };
   let [(state, this), _, _, (shown, window), (context, cx)] =
      [field(0)?, field(1)?, field(2)?, field(3)?, field(4)?];
   let (_, at, app) = word_loads(ix, &steps[context..], cx)
      .into_iter()
      .find(|&(disp, ..)| disp == 0)?;
   let (first, second) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
   let passed = |from: usize, reg: Reg, arg: Reg| {
      let held = RegSet::along(ix.isa, &steps[from..], reg);
      let calls = (from..).zip(&steps[from..]).zip(held);
      let calls = calls.filter(|((_, step), held)| step.op.callee().is_some() && held.has(arg));
      calls.map(|((at, _), _)| at).collect::<Vec<_>>()
   };
   let apps = passed(context + at, app, second);
   passed(shown, window, first)
      .iter()
      .any(|call| apps.contains(call))
      .then(|| active_page(ix, &steps[state..], this))?
}

pub fn settings_section(ix: &CodeMap<'_>) -> Found<Section> {
   const HEAD: usize = 96;
   const IDS: [&[u8]; 8] = [
      b"privacy-loading",
      b"notifications-loading",
      b"accessibility-loading",
      b"overlay-loading",
      b"family-center-loading",
      b"developer-options-loading",
      b"subscriptions-loading",
      b"billing-loading",
   ];
   const ENOUGH: usize = 4;

   let loaders = IDS
      .into_iter()
      .flat_map(|id| ix.literal(id).starts().into_iter().settled());
   let pages = loaders
      .tally()
      .into_iter()
      .filter(|&(ids, _)| ids >= ENOUGH);
   let page = pages
      .map(|(_, page)| page)
      .single("settings page loading ids load")?;
   let func = ix.func(page)?;
   let this = ix.isa.takes_after_slot(0)?;
   let steps = func.flat_steps();
   let head = &steps[..steps.len().min(HEAD)];
   let direct = active_page(ix, head, this).map(|page| (page, SectionArgs::Direct));
   let captured = || Some((captured_page(ix, head)?, SectionArgs::Captured));
   let (page_at, args) = direct
      .or_else(captured)
      .ok_or("settings section active page load not found")?;
   Ok(Section {
      draw: func.start,
      page_at,
      args,
   })
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SettingsTitle {
   pub name:   PageName,
   pub header: TitleHeader,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PageName {
   pub func:      usize,
   pub call:      usize,
   pub translate: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct TitleHeader {
   pub draw: usize,
   pub page: PageArg,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PageArg {
   pub argument: usize,
   pub is_page:  bool,
}

fn page_base(step: &Step, page_offset: usize) -> Option<Reg> {
   let (_, from) = step.op.load()?;
   (from.size == 1 && from.field() == Some(page_offset)).then_some(from.base)
}

pub fn settings_title(ix: &CodeMap<'_>, page_offset: usize) -> Found<SettingsTitle> {
   const HEAD: usize = 40;
   const WINDOWS_ARM_HEAD: usize = 64;
   let name = ix.func(settings_label(ix)?.loader)?;
   let translate = translate_call(ix, &name)?;
   let sidebar = sidebar::Sidebar::find(ix)?.func.start;
   let pointers = ix.image.pointers_to(name.start).into_iter();
   let sites = pointers.flat_map(|slot| ix.uses(slot));
   let callers = ix.funcs(sites.chain(ix.call_sites(name.start)));
   let callers = callers.filter(|func| func.start != sidebar);
   let is_windows_arm = ix.isa == Isa::Aarch64 && ix.image.format == Format::Pe;
   let head = if is_windows_arm {
      WINDOWS_ARM_HEAD
   } else {
      HEAD
   };
   let reads_page = |func: &Func<'_>| {
      let head = func.head(head);
      head
         .iter()
         .any(|step| page_base(step, page_offset).is_some())
   };
   let is_page = !callers.iter().any(reads_page);
   let (header, argument) = if is_page {
      title_helper(ix, name.start, callers)?
   } else {
      let header = callers.filter(reads_page).one("settings header")?;
      (header, state_arg(ix, &header, page_offset)?)
   };
   let steps = header.steps();
   let mut calls = steps.iter().rev();
   let call = calls
      .find(|step| step.op == Op::Call(name.start))
      .ok_or("the settings header never names its page")?;
   Ok(SettingsTitle {
      name:   PageName {
         func: name.start,
         call: call.at,
         translate,
      },
      header: TitleHeader {
         draw: header.start,
         page: PageArg { argument, is_page },
      },
   })
}

fn translate_call(ix: &CodeMap<'_>, name: &Func<'_>) -> Found<usize> {
   const SETUP: usize = 8;
   const STUB: usize = 12;
   let hash = ix.isa.takes_after_slot(2)?;
   let steps = name.flat_steps();
   let sets_hash = |step: &Step| step.op.constant().is_some_and(|(reg, _)| reg == hash);
   let mut calls = (0..steps.len()).rev().filter_map(|at| {
      let callee = steps[at].op.callee()?;
      let mut setup = steps[at.saturating_sub(SETUP)..at].iter();
      setup.any(sets_hash).then_some(callee)
   });
   let translate = calls
      .next()
      .ok_or("the page-name function translates nothing")?;
   if ix.outlined(translate, STUB).is_none() {
      return Ok(translate);
   }
   Err(format!(
      "the page-name function's translate {translate:#x} is a stub"
   ))
}

fn state_arg(ix: &CodeMap<'_>, header: &Func<'_>, page_offset: usize) -> Found<usize> {
   const HEAD: usize = 64;
   const ARGS: usize = 4;
   let mut steps = header.flat_steps();
   steps.truncate(HEAD);
   let reads_page = |&index: &usize| {
      ix.isa.arg(index).is_some_and(|state| {
         let mut held = steps.iter().zip(RegSet::along(ix.isa, &steps, state));
         held.any(|(step, held)| page_base(step, page_offset).is_some_and(|base| held.has(base)))
      })
   };
   let state = (0..ARGS).find(reads_page);
   state.ok_or_else(|| "the settings header reads the page from no argument".to_owned())
}

fn title_helper<'ix>(
   ix: &CodeMap<'ix>,
   name: usize,
   callers: FuncList<'ix>,
) -> Found<(Func<'ix>, usize)> {
   let page = ix.isa.takes_after_slot(0)?;
   let position = ix.isa.position(page);
   let names_own_and_given = |func: &Func<'_>| {
      let steps = func.steps();
      let held = RegSet::along(ix.isa, &steps, page);
      let named = steps
         .iter()
         .zip(held)
         .filter(|(step, _)| step.op == Op::Call(name));
      named.map(|(_, held)| held.has(page)).eq([false, true])
   };
   let helper = callers
      .filter(names_own_and_given)
      .one("settings title helper")?;
   Ok((helper, position.ok_or("the page register is no argument")?))
}

pub fn page_switched(ix: &CodeMap<'_>, page_offset: usize) -> Found<usize> {
   const HEAD: usize = 64;
   const REACH: usize = 16;
   const SETTERS: usize = 3;
   let sets_page = |step: &Step| {
      let callee = step.op.callee();
      stores_page(step, page_offset)
         || callee.is_some_and(|callee| is_page_setter(ix, callee, page_offset))
   };
   let is_told_page = |handler: &Func<'_>| {
      let head = handler.head(HEAD);
      let callers = handler.callers().filter(|caller| {
         let steps = caller.steps();
         let sites = caller.calls_at().into_iter();
         let mut told = sites.filter(|&(_, callee)| callee == handler.start);
         told.any(|(site, _)| {
            let call = steps.partition_point(|step| step.at < site);
            let before = &steps[call.saturating_sub(REACH)..call];
            before.iter().any(sets_page)
         })
      });
      head
         .iter()
         .any(|step| page_base(step, page_offset).is_some())
         && callers.len() >= SETTERS
   };
   let handler = ix
      .source("settings/user/host/load.rs")
      .filter(is_told_page)
      .one("settings page-changed handler")?;
   Ok(handler.start)
}

fn stores_page(step: &Step, page_offset: usize) -> bool {
   let stored = step.op.store();
   stored.is_some_and(|(_, into)| into.size == 1 && into.field() == Some(page_offset))
}

fn is_page_setter(ix: &CodeMap<'_>, callee: usize, page_offset: usize) -> bool {
   const LARGEST: usize = 0x400;
   ix.func(callee).is_ok_and(|func| {
      let mut steps = func.steps().into_iter();
      func.size() <= LARGEST && steps.any(|step| stores_page(&step, page_offset))
   })
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PageSelect {
   pub set_page:  usize,
   pub click_row: usize,
}

pub fn page_select(ix: &CodeMap<'_>, page_offset: usize, changed: usize) -> Found<PageSelect> {
   const HEAD: usize = 16;
   let (state, page) = (ix.isa.takes(0)?, ix.isa.takes(1)?);
   let sets_given_page = |func: &Func<'_>| {
      let mut head = func.flat_steps();
      head.truncate(HEAD);
      let sets_page = |step: &Step| {
         let stored = step.op.store();
         stores_page(step, page_offset)
            && stored
               .is_some_and(|(value, into)| RegSet::of(page).holds(value) && into.base == state)
      };
      let first = head
         .iter()
         .enumerate()
         .find_map(|(at, step)| Some((at, step.op.callee()?)));
      let passes_on = first.is_some_and(|(call, callee)| {
         let setup = &head[..call];
         [state, page].map(|reg| last_write(setup, reg)) == [None; 2]
            && is_page_setter(ix, callee, page_offset)
      });
      head.iter().any(sets_page) || passes_on
   };
   let setters = ix.func(changed)?.callers().filter(sets_given_page);
   let gated = setters.iter().filter_map(|setter| {
      let selects = page_selects(setter);
      (!selects.is_empty()).then_some((setter.start, selects))
   });
   let (set_page, selects) = gated.single("settings page setter")?;
   let click_row = selects.into_iter().agreed("settings page select")?;
   Ok(PageSelect {
      set_page,
      click_row,
   })
}

fn page_selects(setter: &Func<'_>) -> Vec<usize> {
   const REACH: usize = 12;
   let mut selects = Vec::new();
   for caller in setter.callers().iter() {
      let steps = caller.flat_steps();
      let calls = (0..steps.len()).filter(|&at| steps[at].op == Op::Call(setter.start));
      for at in calls {
         let mut before = steps[at.saturating_sub(REACH)..at].iter().rev();
         let (mut compares, mut branches) = (false, false);
         let asked = before.find_map(|step| {
            compares |= matches!(step.op, Op::Cmp { .. });
            branches |= step.op.is_branch();
            step.op.callee()
         });
         let select = asked.filter(|_| compares && branches);
         selects.extend(select.and_then(|callee| caller.through_outlined(callee)));
      }
   }
   selects
}

pub fn settings_layer(ix: &CodeMap<'_>) -> Found<usize> {
   const LAYER: &[u8] = b"settings-layer";
   let names_layer = |func: &Func<'_>| {
      let mut texts = func.loads().into_iter();
      texts.any(|text| ix.image.read(text, LAYER.len()) == Some(LAYER))
   };
   let layers = ix.literal(b"layer-trap-").filter(names_layer);
   Ok(layers.one("settings layer render")?.start)
}
