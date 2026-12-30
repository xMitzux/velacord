use std::collections::HashMap;

use phoenix_hook::image::Format;

use super::icons::icon_of_mana;
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Step,
      Value,
      flow::Val,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

const LIST_LEN: isize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Push {
   Call(usize),
   Inline { grow: usize },
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RowsOfSidebar {
   pub draw:       usize,
   pub stack_args: Option<usize>,
   pub selected:   SelectedPage,
   pub push:       Push,
   pub row:        SidebarRow,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SelectedPage {
   pub map:  usize,
   pub slot: Option<usize>,
   pub call: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SidebarRow {
   pub build: usize,
   pub bytes: usize,
   pub gear:  u16,
   pub click: ClickOnRow,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ClickOnRow {
   pub vtable: usize,
   pub at:     usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GroupInSidebar {
   pub heading:    usize,
   pub experience: Category,
   pub separator:  u32,
   pub icons:      [u16; 5],
   pub list_at:    Option<isize>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Category {
   pub at:   usize,
   pub kind: usize,
}

pub struct Sidebar<'ix> {
   pub func: Func<'ix>,
   steps:    Vec<Step>,
   row:      usize,
   push:     usize,
}

impl<'ix> Sidebar<'ix> {
   const LOG_OUT: &'static [u8] = b"us-logout";

   pub fn find(ix: &'ix CodeMap<'ix>) -> Found<Self> {
      let sidebars = ix.literal(Self::LOG_OUT);
      sidebars
         .iter()
         .decoded("sidebar render", |func| Self::read(ix, func))
   }

   fn read(ix: &CodeMap<'_>, func: &Func<'ix>) -> Found<Self> {
      const LEAST: usize = 3;
      let steps = func.steps();
      let names_log_out = |step: &Step| {
         let text = step.op.address();
         text.is_some_and(|(_, text)| {
            ix.image.read(text, Self::LOG_OUT.len()) == Some(Self::LOG_OUT)
         })
      };
      let named = steps.iter().position(names_log_out);
      let named = named.ok_or("the sidebar never takes the address of its log out id")?;
      let mut callees = steps[named..]
         .iter()
         .filter_map(|step| func.past_split_parts(step.op.callee()?));
      let (Some(row), Some(push)) = (callees.next(), callees.next()) else {
         return Err("the row to log out never shows up".to_owned());
      };
      let calls = func.calls().into_iter();
      let pushes = calls.filter(|&callee| callee == push).count();
      if pushes < LEAST {
         return Err(format!(
            "the sidebar pushes only {pushes} entries with {push:#x}"
         ));
      }
      Ok(Self {
         func: *func,
         steps,
         row,
         push,
      })
   }
}

pub fn rows_in_sidebar(ix: &CodeMap<'_>, page_offset: usize) -> Found<RowsOfSidebar> {
   const CLICK: usize = 8;
   let sidebar = Sidebar::find(ix)?;
   let bytes = entry_size(&ix.func(sidebar.push)?)?;
   let click = click_handler(ix, sidebar.row)?;
   if click.at < CLICK || click.at + CLICK > bytes {
      return Err(format!(
         "the click of the log out row at {:#x} is outside its {bytes:#x} bytes",
         click.at
      ));
   }
   let push = push_kind(ix, &sidebar, bytes)?;
   let selected = selected_page(ix, &sidebar.steps, page_offset)?;
   Ok(RowsOfSidebar {
      draw: sidebar.func.start,
      stack_args: arguments_on_stack(ix, &sidebar.func),
      selected,
      push,
      row: SidebarRow {
         build: sidebar.row,
         bytes,
         gear: icon_of_mana(ix, "Settings")?,
         click,
      },
   })
}

fn entry_size(push: &Func<'_>) -> Found<usize> {
   const LARGEST: usize = 0x200;
   let steps = push.steps();
   let sizes = steps.iter().filter_map(|step| {
      match (step.op.constant(), step.op.store()) {
         (Some((_, value)), _) | (_, Some((Value::Imm(value), _))) => usize::try_from(value).ok(),
         _ => None,
      }
   });
   let largest = sizes.filter(|&size| size <= LARGEST).max();
   largest.ok_or_else(|| format!("{push:?} copies no entry of a fixed size"))
}

fn push_kind(ix: &CodeMap<'_>, sidebar: &Sidebar<'_>, entry_size: usize) -> Found<Push> {
   let push = sidebar.push;
   let steps = ix.func(push)?.plain_steps();
   let mut stores = steps.iter().filter_map(|step| step.op.store());
   if stores.any(|(_, into)| into.disp == LIST_LEN && into.size == 8) {
      return Ok(Push::Call(push));
   }
   let body = Body::new(ix, sidebar.steps.clone());
   if pushes_in_place(ix, &sidebar.func, &body, push, entry_size).is_empty() {
      return Err(format!("{push:#x} adds nothing to the list of the sidebar"));
   }
   Ok(Push::Inline { grow: push })
}

fn click_handler(ix: &CodeMap<'_>, row: usize) -> Found<ClickOnRow> {
   const SCATTERED: usize = 6;
   let steps = ix.func(row)?.plain_steps();
   let is_merged = ix.isa == Isa::Aarch64 && !ix.image.has_function_starts();
   let reach = if is_merged { SCATTERED } else { 1 };
   let mut handlers = steps.iter().enumerate().rev().filter_map(|(at, step)| {
      let (reg, vtable) = step.op.address()?;
      let mut next = steps[at + 1..].iter().take(reach);
      let used = next.find_map(|step| {
         match step.op.stores().next() {
            Some((Value::Reg(stored), into)) if stored == reg && into.size == 8 => {
               Some(into.field())
            },
            _ => step.sets(reg).then_some(None),
         }
      });
      let at = used??;
      Some(ClickOnRow { vtable, at })
   });
   handlers
      .next()
      .ok_or_else(|| format!("the log out row {row:#x} stores no click handler"))
}

fn selected_page(ix: &CodeMap<'_>, steps: &[Step], page_offset: usize) -> Found<SelectedPage> {
   let first = ix.isa.takes(0)?;
   let is_windows_arm = ix.isa == Isa::Aarch64 && ix.image.format == Format::Pe;
   let reach = if is_windows_arm { 4 } else { 2 };
   let reads_page = |step: &Step| {
      step.op.load().is_some_and(|(reg, from)| {
         let is_whole = from.size == 1 || from.size == 4 && reg == first;
         is_whole && from.field() == Some(page_offset)
      })
   };
   let reads = (0..steps.len()).filter(|&at| reads_page(&steps[at]));
   let maps = reads.filter_map(|at| {
      let mut next = steps.get(at + 1..=at + reach)?.iter();
      next.find_map(|step| {
         Some(SelectedPage {
            map:  step.op.callee()?,
            slot: slot_in_call(ix, step),
            call: step.at,
         })
      })
   });
   let mut maps = maps.collect::<Vec<_>>();
   if maps.len() > 1 {
      let is_plain = |target: usize| {
         ix.func(target).is_ok_and(|func| {
            let mut steps = func.plain_steps().into_iter();
            steps.all(|step| !matches!(step.op, Op::Addr { .. } | Op::Global { .. } | Op::Call(_)))
         })
      };
      maps.retain(|page| is_plain(page.map));
   }
   maps
      .into_iter()
      .single("the map from the sidebar to its page")
}

fn slot_in_call(ix: &CodeMap<'_>, step: &Step) -> Option<usize> {
   if !matches!(step.native, Native::X86(iced_x86::Mnemonic::Call)) {
      return None;
   }
   let insn = ix
      .x86(step)
      .filter(iced_x86::Instruction::is_ip_rel_memory_operand)?;
   usize::try_from(insn.ip_rel_memory_address()).ok()
}

pub fn group_in_settings_sidebar(ix: &CodeMap<'_>, rows: &RowsOfSidebar) -> Found<GroupInSidebar> {
   const LONGEST: usize = 0x1000;
   const REACH: usize = 8;
   const ICONS: [&str; 5] = [
      "Settings",
      "PuzzlePiece",
      "PaintPalette",
      "Globe",
      "Download",
   ];
   let sidebar = ix.func(rows.draw)?;
   let body = Body::new(ix, sidebar.plain_steps());
   let (at, last) = category_load(ix, &body, "USER_SETTINGS_UTILITY_SECTION")?;
   let (_, first) = category_load(ix, &body, "USER_SETTINGS_USER_SECTION")?;
   if last < first || last - first > LONGEST {
      return Err(format!(
         "no list of categories lies between {first:#x} and {last:#x}"
      ));
   }
   let mut categories = (first..last).step_by(size_of::<usize>());
   let experience = categories.find_map(|at| {
      let kind = kind_of_category(ix, at, "USER_SETTINGS_EXPERIENCE_SECTION")?;
      Some(Category { at, kind })
   });
   let experience = experience.ok_or("the sidebar has no Experience category")?;
   let mut next = body.after(at).take(REACH);
   let heading = next
      .find_map(|line| sidebar.past_split_parts(line.op().callee()?))
      .ok_or("the sidebar builds no category")?;
   let (inline, list_at) = match rows.push {
      Push::Call(_) => (Vec::new(), None),
      Push::Inline { grow } => {
         let inline = pushes_in_place(ix, &sidebar, &body, grow, rows.row.bytes);
         let list_at = list_from_heading(&sidebar, &body, heading, &inline)?;
         (inline, Some(list_at))
      },
   };
   let separator = pushed_tag(&sidebar, &body, at, rows.push, &inline);
   Ok(GroupInSidebar {
      heading,
      experience,
      separator: separator.ok_or("the sidebar puts no separator before its last category")?,
      icons: ICONS.map(|name| icon_of_mana(ix, name).unwrap_or(rows.row.gear)),
      list_at,
   })
}

fn pushed_tag(
   sidebar: &Func<'_>,
   body: &Body,
   before: usize,
   push: Push,
   inline: &[InlinePush],
) -> Option<u32> {
   const MOST: u64 = 32;
   let mut tags = HashMap::new();
   let mut last = None;
   for line in body.lines().take(before) {
      if let Some((value, into)) = line.op().store()
         && into.size == 4
         && let Some(slot) = line.on_stack(into)
      {
         tags.insert(slot, line.number(value));
      }
      let Some(callee) = line.op().callee() else {
         continue;
      };
      let tag = |slot: &isize| tags.get(slot).copied().flatten();
      match push {
         Push::Call(push) if sidebar.past_split_parts(callee) == Some(push) => {
            last = match line.arg(1) {
               Val::Stack(entry) => tag(&entry),
               _ => None,
            };
         },
         Push::Call(_) => {},
         Push::Inline { .. } => {
            if let Some(push) = inline.iter().find(|push| push.at == line.at) {
               last = push.entries.iter().find_map(tag);
            }
         },
      }
   }
   let tag = last.filter(|&tag| tag < MOST)?;
   u32::try_from(tag).ok()
}

fn category_load(ix: &CodeMap<'_>, body: &Body, key: &str) -> Found<(usize, usize)> {
   let mut loads = body.lines().filter_map(|line| {
      let (_, category) = line.op().address()?;
      kind_of_category(ix, category, key).map(|_| (line.at, category))
   });
   loads
      .next()
      .ok_or_else(|| format!("the sidebar never loads the category {key}"))
}

fn kind_of_category(ix: &CodeMap<'_>, at: usize, key: &str) -> Option<usize> {
   const WORD: usize = size_of::<usize>();
   let [kind, text, len] = [0, 1, 2].map(|word| ix.image.one_word_from(at + word * WORD));
   let kind = kind.filter(|&kind| kind <= 1 && len == Some(key.len()))?;
   (ix.image.read(text?, key.len()) == Some(key.as_bytes())).then_some(kind)
}

struct InlinePush {
   at:      usize,
   list:    isize,
   entries: Vec<isize>,
}

fn pushes_in_place(
   ix: &CodeMap<'_>,
   sidebar: &Func<'_>,
   body: &Body,
   grow: usize,
   entry_size: usize,
) -> Vec<InlinePush> {
   const REACH: usize = 47;
   let copies = body.copies(ix).filter(|copy| copy.len == entry_size);
   let copies = copies.collect::<Vec<_>>();
   let grows = body
      .calls()
      .filter(|&(_, callee)| sidebar.past_split_parts(callee) == Some(grow));
   let pushes = grows.filter_map(|(call, _)| {
      let Val::Stack(list) = call.arg(0) else {
         return None;
      };
      let near = || body.after(call.at).take(REACH);
      let counts = near().any(|line| {
         let word = line.op().store().filter(|(_, into)| into.size == 8);
         word.is_some_and(|(_, into)| line.on_stack(into) == Some(list + LIST_LEN))
      });
      let within = call.at + 1..=call.at + REACH;
      let entries = copies.iter().filter(|copy| within.contains(&copy.at));
      let entries = entries.filter_map(|copy| {
         match copy.from {
            Val::Stack(entry) => Some(entry),
            _ => None,
         }
      });
      let moved = near().filter_map(|line| {
         let (false, 1, from) = line.op().vectors()? else {
            return None;
         };
         line.on_stack(from)
      });
      counts.then(|| {
         InlinePush {
            at: call.at,
            list,
            entries: entries.chain(moved).collect(),
         }
      })
   });
   pushes.collect()
}

fn list_from_heading(
   sidebar: &Func<'_>,
   body: &Body,
   heading: usize,
   inline: &[InlinePush],
) -> Found<isize> {
   const REACH: usize = 16;
   let mut found = Vec::new();
   let headings = body
      .calls()
      .filter(|&(_, callee)| sidebar.past_split_parts(callee) == Some(heading));
   for (line, _) in headings {
      let site = line.step.at;
      let Val::Stack(entry) = line.slot() else {
         return Err(format!("the category at {site:#x} is built off the stack"));
      };
      let near = line.at + 1..=line.at + REACH;
      let mut pushes = inline.iter().filter(|push| near.contains(&push.at));
      let push = pushes
         .find(|push| push.entries.contains(&entry))
         .ok_or_else(|| format!("the category at {site:#x} is not pushed next"))?;
      let mut between = body.after(line.at).take(push.at - line.at - 1);
      let reads_len = between.any(|line| {
         let word = line.op().loads_word();
         word.is_some_and(|(_, from)| line.on_stack(from) == Some(push.list + LIST_LEN))
      });
      if !reads_len {
         return Err(format!("the sidebar keeps its length across {site:#x}"));
      }
      found.push(push.list - entry);
   }
   found.into_iter().agreed("sidebar list from its categories")
}
