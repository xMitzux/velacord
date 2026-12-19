use iced_x86::Mnemonic;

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
         self,
         Val,
      },
   },
   layout,
   locate::{
      CodePatch,
      Frame,
      rows,
      selectable::holders,
   },
   one,
};

const SIDEBAR_RESIZE: &[u8] = b"sidebar_resize::SidebarResize";
const SIDEBAR_HANDLE_ID: &[u8] = b"channel-sidebar-resize";
const TOOLBAR_MEMBERS_ID: &[u8] = b"tb-members";
const BUTTON_LAST_PARAM: usize = 6;
const STACK_ARGS: u64 = 0x80;
const SMALL: usize = 0x60;
const HANDLE_REACH: usize = 0x400;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelSidebar {
   pub width:          usize,
   pub column:         usize,
   pub column_site:    usize,
   pub publish:        usize,
   pub workspace_site: Option<usize>,
   pub rail:           usize,
   pub gate:           HandleGate,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum HandleGate {
   Call { covered: usize, site: usize },
   Field(CodePatch),
}

pub fn channel_sidebar(ix: &Index<'_>) -> Found<ChannelSidebar> {
   let named = ix.literal(SIDEBAR_RESIZE);
   if named.is_empty() {
      return Err("SidebarResize is never named in code".to_owned());
   }
   let reads = named
      .iter()
      .filter(|func| func.size() <= SMALL / 4)
      .flat_map(Func::callers)
      .chain(named.iter().copied())
      .collect::<Vec<_>>();
   let mut widths = reads
      .iter()
      .flat_map(Func::callers)
      .filter(|func| {
         func.size() <= SMALL
            && matches!(flat_calls(func)[..], [(_, read)] if reads.iter().any(|it| it.start == read))
            && straight(func)
      })
      .collect::<Vec<_>>();
   widths.sort_unstable_by_key(|func| func.start);
   widths.dedup_by_key(|func| func.start);
   let split = |func: &Func<'_>| {
      let (publishes, columns) = width_callers(ix, func);
      matches!((&publishes[..], &columns[..]), ([_], [column])
         if straight(column) && flat_calls(column).len() == 2)
   };
   if !widths.iter().any(split) {
      widths = named.iter().copied().filter(split).collect();
   }
   let width = one("sidebar width getter", &widths)?;
   let (publishes, columns) = width_callers(ix, &width);
   let publish = one("sidebar width publish", &publishes)?;
   let column = one("sidebar column width", &columns)?;
   let rail = flat_calls(&column)
      .into_iter()
      .map(|(_, callee)| callee)
      .skip_while(|&callee| callee != width.start)
      .nth(1)
      .ok_or_else(|| format!("sidebar column width {column:?} calls nothing after the width"))?;
   let column_site = column
      .steps()
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Call(callee) if column.through_outlined(callee) == Some(width.start) => {
               Some(step.at)
            },
            _ => None,
         }
      })
      .ok_or_else(|| format!("sidebar column width {column:?} never calls the width"))?;
   if ix.func(rail)?.size() > SMALL {
      return Err(format!("sidebar rail width {rail:#x} is no small function"));
   }
   let (gate, workspace_site) = match inlined_publish(ix, publish.start, width.start)? {
      Some((site, gate)) => (gate, Some(site)),
      None => (covered(ix, publish.start)?, None),
   };
   Ok(ChannelSidebar {
      width: width.start,
      column: column.start,
      column_site,
      publish: publish.start,
      workspace_site,
      rail,
      gate,
   })
}

fn width_callers<'ix>(ix: &Index<'_>, width: &Func<'ix>) -> (Vec<Func<'ix>>, Vec<Func<'ix>>) {
   width
      .callers()
      .filter(|func| func.size() <= SMALL)
      .into_iter()
      .partition(|func| stack_call(ix, &func.flat_steps(), width.start).is_some())
}

fn inlined_publish(
   ix: &Index<'_>,
   publish: usize,
   width: usize,
) -> Found<Option<(usize, HandleGate)>> {
   let (load, _) = exact_load(ix, SIDEBAR_HANDLE_ID)?;
   let Some(render) = ix.function(load) else {
      return Ok(None);
   };
   let calls = render.calls();
   if calls.contains(&publish) || !calls.contains(&width) {
      return Ok(None);
   }
   let steps = render.steps();
   let sites = steps
      .iter()
      .filter(|step| step.op == Op::Call(width))
      .map(|step| step.at)
      .collect::<Vec<_>>();
   let site = one("sidebar width call in the workspace", &sites)?;
   let published = stack_call(ix, &steps, width)
      .ok_or_else(|| format!("{render:?} reads the width at {site:#x} but never publishes it"))?;
   let gate = field_gate(ix, &steps, published)
      .ok_or_else(|| format!("no sidebar handle flag is tested after {published:#x}"))??;
   Ok(Some((site, HandleGate::Field(gate))))
}

fn straight(func: &Func<'_>) -> bool {
   let steps = func.flat_steps();
   steps.last().is_some_and(|step| step.op == Op::Ret)
      && !steps
         .iter()
         .any(|step| matches!(step.op, Op::Branch(_) | Op::Jump(_)))
}

fn stack_call(ix: &Index<'_>, steps: &[Step], width: usize) -> Option<usize> {
   const CALLS: usize = 3;
   let args = [2, 3].map(|index| ix.isa.arg(index));
   let mut past_width = 0;
   let mut passes = None;
   flow::walk(ix.isa, steps, |_, step, regs| {
      let Op::Call(callee) = step.op else {
         return;
      };
      if callee == width {
         past_width = 1;
      } else if (1..=CALLS).contains(&past_width) && passes.is_none() {
         past_width += 1;
         let stacked = args
            .into_iter()
            .flatten()
            .any(|arg| matches!(regs[usize::from(arg)], Val::Stack(_)));
         passes = stacked.then_some(step.at);
      }
   });
   passes
}

fn covered(ix: &Index<'_>, publish: usize) -> Found<HandleGate> {
   let (mut load, id) = exact_load(ix, SIDEBAR_HANDLE_ID)?;
   let mut render = ix
      .function(load)
      .ok_or_else(|| format!("the sidebar handle id load at {load:#x} is in no function"))?;
   if !render.calls().contains(&publish)
      && let [site] = ix.call_sites(render.start)[..]
   {
      load = site;
      render = ix
         .function(site)
         .ok_or_else(|| format!("the sidebar handle helper's call {site:#x} is in no function"))?;
   }
   let steps = render.steps();
   let calls = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => Some((step.at, render.through_outlined(callee)?)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let after = calls
      .iter()
      .position(|&(_, callee)| callee == publish)
      .ok_or_else(|| format!("{render:?} loads the sidebar handle id but never publishes"))?;
   if let Some(patch) = field_gate(ix, &steps, calls[after].0) {
      return patch.map(HandleGate::Field);
   }
   let &(site, covered) = calls
      .get(after + 1)
      .ok_or("nothing is called after the sidebar width publish")?;
   if !(site..site + HANDLE_REACH).contains(&load) {
      return Err(format!(
         "the sidebar handle id {id:#x} loads at {load:#x}, not just past {site:#x}"
      ));
   }
   let callers = ix.func(covered)?.callers();
   let in_render = |caller: &Func<'_>| {
      let outer = caller.callers().one("").map(|outer| outer.start);
      caller.start == render.start || outer == Ok(render.start)
   };
   if !matches!(ix.isa, Isa::X86_64 { .. }) && !callers.iter().all(in_render) {
      return Err(format!(
         "the sidebar handle gate {covered:#x} has {} callers",
         callers.len()
      ));
   }
   Ok(HandleGate::Call { covered, site })
}

fn field_gate(ix: &Index<'_>, steps: &[Step], publish_at: usize) -> Option<Found<CodePatch>> {
   let sp = ix.isa.sp();
   let x86 = matches!(ix.isa, Isa::X86_64 { .. });
   let restores = |step: &Step| {
      matches!(step.op, Op::Load { base, .. } | Op::LoadPair { base, .. } if base == sp)
         || matches!(step.native, Native::X86(Mnemonic::Pop))
   };
   let frame = steps
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Move { dst, src } if src == sp => Some(dst),
            Op::Offset { reg, base, .. } if x86 && base == sp => Some(reg),
            _ => None,
         }
      })
      .filter(|&reg| {
         steps
            .iter()
            .filter(|step| step.writes & 1 << reg != 0 && !restores(step))
            .count()
            == 1
      })
      .unwrap_or(sp);
   let in_frame = |base: Reg| base == sp || base == frame;
   let after = steps.iter().position(|step| step.at == publish_at)? + 1;
   let window = steps
      .get(after..after + 6)?
      .iter()
      .take_while(|step| !flow::calls(step))
      .collect::<Vec<_>>();
   let (at, offset) = window.iter().enumerate().find_map(|(at, step)| {
      match step.op {
         Op::Load { base, offset, .. } if !x86 && in_frame(base) => Some((at, offset)),
         Op::CmpMem {
            base,
            offset,
            size: 1,
            value: 0,
         } if x86 && in_frame(base) => Some((at, offset)),
         _ => None,
      }
   })?;
   let branch = if x86 {
      window
         .get(at + 1)
         .filter(|step| matches!(step.op, Op::Branch(_)))?
   } else {
      window[at + 1..]
         .iter()
         .find(|step| matches!(step.op, Op::Branch(_)))?
   };
   let stores = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| {
         matches!(step.op, Op::Store { base, offset: stored, .. }
            if in_frame(base) && stored == offset)
      })
      .collect::<Vec<_>>();
   let [(store_at, store)] = stores[..] else {
      return Some(Err(format!(
         "the sidebar handle flag at sp+{offset:#x} has {} stores",
         stores.len()
      )));
   };
   let Op::Store {
      value: Value::Reg(held),
      ..
   } = store.op
   else {
      return Some(Err(format!(
         "the sidebar handle flag store {:#x} keeps no register",
         store.at
      )));
   };
   let load = steps[store_at.saturating_sub(3)..store_at]
      .iter()
      .rev()
      .find(|step| {
         matches!(step.op, Op::Load { reg, size: 1, base, .. } if reg == held && !in_frame(base))
      });
   let Some(load) = load else {
      return Some(Err(format!(
         "the sidebar handle flag store {:#x} keeps no byte the render loaded",
         store.at
      )));
   };
   if x86 {
      return Some(covered_compare(ix, window[at], branch));
   }
   let set = 0x5280_0020 | u32::from(held);
   Some(CodePatch::at(ix, load.at, &set.to_le_bytes()))
}

fn covered_compare(ix: &Index<'_>, compare: &Step, branch: &Step) -> Found<CodePatch> {
   if !matches!(branch.native, Native::X86(Mnemonic::Je | Mnemonic::Jne)) {
      return Err(format!(
         "the sidebar handle flag's branch {:#x} is no je or jne",
         branch.at
      ));
   }
   let len = usize::from(compare.len);
   let bytes = ix
      .image
      .read(compare.at, len)
      .ok_or_else(|| format!("{:#x} is unmapped", compare.at))?;
   let opcode = bytes.iter().find(|&&byte| byte & 0xF0 != 0x40);
   if opcode != Some(&0x80) || bytes.last() != Some(&0) {
      return Err(format!(
         "the sidebar handle flag's test {:#x} is no cmp byte with an immediate 0",
         compare.at
      ));
   }
   CodePatch::at(ix, compare.at + len - 1, &[2])
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelToolbar {
   pub button:       usize,
   pub append:       usize,
   pub members_id:   usize,
   pub button_size:  usize,
   pub toolbar_size: usize,
   pub on_click:     usize,
   pub flag:         bool,
}

pub fn channel_toolbar(ix: &Index<'_>) -> Found<ChannelToolbar> {
   let loads = ix
      .text(TOOLBAR_MEMBERS_ID)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .collect::<Vec<_>>();
   let mut found = Vec::new();
   let mut missed = None;
   for &(load, members_id) in &loads {
      match toolbar_at(ix, load, members_id) {
         Ok(toolbar) => found.push(toolbar),
         Err(err) => missed = Some(err),
      }
   }
   let shape = |toolbar: &ChannelToolbar| {
      (
         toolbar.button,
         toolbar.append,
         toolbar.members_id,
         toolbar.button_size,
         toolbar.toolbar_size,
         toolbar.on_click,
         toolbar.flag,
      )
   };
   found.sort_unstable_by_key(shape);
   found.dedup_by(|a, b| shape(a) == shape(b));
   match found[..] {
      [toolbar] => Ok(toolbar),
      [] => Err(missed.unwrap_or_else(|| "tb-members load matched 0 times".to_owned())),
      _ => Err(format!("the members toolbar matched {} times", found.len())),
   }
}

fn toolbar_at(ix: &Index<'_>, load: usize, members_id: usize) -> Found<ChannelToolbar> {
   let toolbar = ix
      .function(load)
      .ok_or_else(|| format!("the members button id load at {load:#x} is in no function"))?;
   let id_arg = ix.isa.slot_arg(0).ok_or("no id argument register")?;
   let steps = toolbar.flat_steps();

   let mut builds = Vec::new();
   let mut loaded = false;
   flow::walk(ix.isa, &steps, |index, step, regs| {
      loaded |= step.at == load;
      if let Op::Call(callee) = step.op
         && loaded
         && builds.is_empty()
         && regs[usize::from(id_arg)] == Val::Addr(members_id)
      {
         builds.push((index, callee));
      }
   });
   let (built, button) = one("members toolbar button builder", &builds)?;

   let returned = built
      + steps[built..]
         .iter()
         .position(|step| step.op == Op::Ret)
         .ok_or("the members toolbar never returns past its button")?;
   let (appended, append) = steps[..returned]
      .iter()
      .enumerate()
      .rev()
      .find_map(|(index, step)| {
         match step.op {
            Op::Call(callee) => Some((index, callee)),
            _ => None,
         }
      })
      .ok_or("the members toolbar calls nothing before it returns")?;
   if append == button || appended <= built {
      return Err(format!(
         "the members toolbar appends with {append:#x} before building with {button:#x}"
      ));
   }

   let between = steps[built + 1..appended]
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   if between.iter().any(|&callee| {
      callee == append
         || ix
            .func(callee)
            .is_ok_and(|func| func.calls().contains(&append))
   }) {
      return Err(format!(
         "the members toolbar appends with {append:#x} before its last call"
      ));
   }
   let handlers = between
      .iter()
      .filter_map(|&callee| handler_store(ix, callee))
      .collect::<Vec<_>>();
   let (on_click, button_size) = one("members toolbar click handler", &handlers)?;
   let toolbar_arg = ix.isa.slot_arg(0).ok_or("no toolbar argument register")?;
   let appends = ix.func(append)?.flat_steps();
   let mut toolbar_sizes = copies_from(ix, &appends, toolbar_arg);
   if toolbar_sizes.is_empty() {
      toolbar_sizes.extend(inline_move(ix, &appends, toolbar_arg));
   }
   let toolbar_size = one("members toolbar append copy", &toolbar_sizes)?;
   if on_click + 16 > button_size {
      return Err(format!(
         "the toolbar button click handler +{on_click:#x} sits past its {button_size:#x} bytes"
      ));
   }
   if button_size.max(toolbar_size) > layout::SCRATCH_CAP {
      return Err(format!(
         "the toolbar ({toolbar_size:#x} bytes) or its button ({button_size:#x}) outgrows the \
          scratch buffers"
      ));
   }
   let flag = match last_param(ix, button)? {
      BUTTON_LAST_PARAM => true,
      last if last + 1 == BUTTON_LAST_PARAM => false,
      last => {
         return Err(format!(
            "the toolbar button {button:#x} takes {} arguments",
            last + 1
         ));
      },
   };
   Ok(ChannelToolbar {
      button,
      append,
      members_id,
      button_size,
      toolbar_size,
      on_click,
      flag,
   })
}

fn last_param(ix: &Index<'_>, func: usize) -> Found<usize> {
   let func = ix.func(func)?;
   let mut last = None;
   match ix.isa {
      Isa::X86_64 { win64 } => {
         use iced_x86::{
            Decoder,
            DecoderOptions,
            OpKind,
            Register,
         };
         let (registers, first) = if win64 { (4, 0x28) } else { (6, 8) };
         let code = ix
            .image
            .read(func.start, func.size())
            .ok_or_else(|| format!("{:#x} is unmapped", func.start))?;
         let mut depth = 0_u64;
         let mut framed = None;
         for insn in Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE).iter() {
            match insn.mnemonic() {
               Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret => break,
               Mnemonic::Push => depth += 8,
               Mnemonic::Sub
                  if insn.op0_register() == Register::RSP
                     && insn.op1_kind() != OpKind::Register =>
               {
                  depth += insn.immediate(1);
               },
               Mnemonic::Mov
                  if insn.op0_register() == Register::RBP
                     && insn.op1_register() == Register::RSP =>
               {
                  framed = Some(depth);
               },
               _ => {},
            }
            if insn.mnemonic() == Mnemonic::Lea
               || insn.op0_kind() == OpKind::Memory
               || insn.memory_index() != Register::None
               || !(0..insn.op_count()).any(|op| insn.op_kind(op) == OpKind::Memory)
            {
               continue;
            }
            let below = match insn.memory_base() {
               Register::RSP => Some(depth),
               Register::RBP => framed,
               _ => None,
            };
            if let Some(entry) =
               below.and_then(|below| insn.memory_displacement64().checked_sub(below))
               && (first..first + STACK_ARGS).contains(&entry)
            {
               let index = registers + usize::try_from((entry - first) / 8).unwrap_or(0);
               last = last.max(Some(index - 1));
            }
         }
      },
      _ => {
         let mut written = 0_u32;
         for step in func.steps() {
            if flow::calls(&step) {
               break;
            }
            let read = match step.op {
               Op::Move { src, .. } => Some(src),
               Op::Store {
                  value: Value::Reg(value),
                  ..
               } => Some(value),
               _ => None,
            };
            if let Some(reg) = read.filter(|&reg| reg < 8 && written & 1 << reg == 0) {
               last = last.max(Some(usize::from(reg)));
            }
            written |= step.writes;
         }
      },
   }
   last.ok_or_else(|| format!("{:#x} reads no argument", func.start))
}

fn handler_store(ix: &Index<'_>, setter: usize) -> Option<(usize, usize)> {
   let button = ix.isa.slot_arg(0)?;
   let steps = ix.func(setter).ok()?.flat_steps();
   let held = holders(ix.isa, &steps, button);
   let mut words = Vec::new();
   let mut vtables = Vec::new();
   flow::walk(ix.isa, &steps, |index, step, regs| {
      let holds = |reg: Reg| held[index] & 1 << reg != 0;
      let vtable = |reg: Reg| matches!(regs[usize::from(reg)], Val::Addr(_));
      match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } if holds(base) => {
            words.push(offset);
            if vtable(value) {
               vtables.push(offset - 8);
            }
         },
         Op::StorePair {
            values: [_, value],
            base,
            offset,
            size: 8,
         } if holds(base) && vtable(value) => {
            words.push(offset);
            vtables.push(offset);
         },
         _ => {},
      }
   });
   let mut on_clicks = vtables
      .into_iter()
      .filter(|offset| words.contains(offset))
      .filter_map(|offset| usize::try_from(offset).ok())
      .collect::<Vec<_>>();
   on_clicks.sort_unstable();
   on_clicks.dedup();
   let [on_click] = on_clicks[..] else {
      return None;
   };
   let [size] = copies_from(ix, &steps, button)[..] else {
      return None;
   };
   Some((on_click, size))
}

fn copies_from(ix: &Index<'_>, steps: &[Step], src: Reg) -> Vec<usize> {
   let held = holders(ix.isa, steps, src);
   let (Some(from), Some(len)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Vec::new();
   };
   let mut sizes = Vec::new();
   flow::walk(ix.isa, steps, |index, step, regs| {
      let holds = |reg: Reg| held[index] & 1 << reg != 0;
      let imm = |reg: Reg| {
         match regs[usize::from(reg)] {
            Val::Imm(value) => usize::try_from(value).ok(),
            _ => None,
         }
      };
      let size = match (step.op, step.native) {
         (Op::Jump(_), _) if holds(from) => imm(len),
         _ if flow::calls(step) && holds(from) => imm(len),
         (_, Native::X86(Mnemonic::Movsb)) if holds(6) => imm(1),
         (_, Native::X86(Mnemonic::Movsq)) if holds(6) => imm(1).map(|words| words * 8),
         _ => None,
      };
      sizes.extend(size);
   });
   sizes.sort_unstable();
   sizes.dedup();
   sizes
}

pub(crate) fn inline_move(ix: &Index<'_>, steps: &[Step], src: Reg) -> Option<usize> {
   let body = &steps[..steps.iter().position(|step| step.op == Op::Ret)?];
   let from = holders(ix.isa, body, src);
   let to = holders(ix.isa, body, ix.isa.slot()?);
   let mut read = Vec::new();
   let mut written = Vec::new();
   for (index, step) in body.iter().enumerate() {
      let (base, offset, size, store) = match step.op {
         Op::Load {
            base, offset, size, ..
         }
         | Op::VecLoad {
            base, offset, size, ..
         } => (base, offset, usize::from(size), false),
         Op::LoadPair {
            base, offset, size, ..
         }
         | Op::VecLoadPair {
            base, offset, size, ..
         } => (base, offset, 2 * usize::from(size), false),
         Op::Store {
            base, offset, size, ..
         }
         | Op::VecStore {
            base, offset, size, ..
         } => (base, offset, usize::from(size), true),
         Op::StorePair {
            base, offset, size, ..
         }
         | Op::VecStorePair {
            base, offset, size, ..
         } => (base, offset, 2 * usize::from(size), true),
         _ => continue,
      };
      let (held, spans) = if store {
         (to[index], &mut written)
      } else {
         (from[index], &mut read)
      };
      if held & 1 << base != 0 {
         spans.push((usize::try_from(offset).ok()?, size));
      }
   }
   written.sort_unstable();
   let end = written.iter().try_fold(0, |end, span| {
      (span.0 == end && read.contains(span)).then_some(end + span.1)
   })?;
   (end > 0).then_some(end)
}

fn flat_calls(func: &Func<'_>) -> Vec<(usize, usize)> {
   func
      .flat_steps()
      .iter()
      .enumerate()
      .filter_map(|(index, step)| {
         match step.op {
            Op::Call(callee) => Some((index, callee)),
            _ => None,
         }
      })
      .collect()
}

fn exact_load(ix: &Index<'_>, id: &[u8]) -> Found<(usize, usize)> {
   let loads = ix
      .text(id)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .collect::<Vec<_>>();
   one(&format!("{} load", String::from_utf8_lossy(id)), &loads)
}

const CHANNEL_ROW_ID: &[u8] = b"sidebar-channel";
const CHANNEL_NAME_ID: &[u8] = b"ch-name";
const LIST_ITEM_SOURCE: &str = "list_item.rs";
const MAX_LABEL_SETTER: usize = 0x100;
const ID_WINDOW: usize = 8;
const TRACE: usize = 64;
const RBP: Reg = 5;
const PROLOGUE: usize = 32;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelRow {
   pub func:    usize,
   pub site:    usize,
   pub setter:  usize,
   pub frame:   Frame,
   pub channel: usize,
   pub name:    usize,
   pub label:   usize,
   pub args:    Option<RenderArgs>,
   pub start:   Option<StartSlot>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct StartSlot {
   pub site: usize,
   pub slot: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RenderArgs {
   pub window: usize,
   pub app:    usize,
}

pub fn channel_row(ix: &Index<'_>) -> Found<ChannelRow> {
   crate::locate::one_decoded("channel row", ix.literal(CHANNEL_ROW_ID), |func| {
      if ix.isa == (Isa::X86_64 { win64: true }) {
         frame_row(ix, func)
      } else {
         stack_row(ix, func)
      }
   })
}

fn frame_row(ix: &Index<'_>, func: Func<'_>) -> Found<ChannelRow> {
   let steps = func.steps();
   let names = ix.text(CHANNEL_NAME_ID);
   let loads = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Addr { reg, target } if names.contains(&target) => Some((at, reg)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (name_at, name) = one("channel name id load", &loads)?;
   let keyed = name_at + 1..steps.len().min(name_at + 1 + ID_WINDOW);
   let ids = keyed
      .clone()
      .filter_map(|at| {
         match steps[at].op {
            Op::Store {
               value: Value::Reg(reg),
               base,
               size: 8,
               ..
            } if reg == name && setter_of(ix, &steps, at, reg) == Some(name_at) => Some(base),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let id = one("channel name id store", &ids)?;
   let channels = keyed
      .filter_map(|at| {
         match steps[at].op {
            Op::Store {
               value: Value::Reg(reg),
               base,
               offset: 8,
               size: 8,
            } if base == id => Some((at, reg)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (stored_at, channel) = one("channel id store", &channels)?;
   let (loaded_at, channel) = setter_of(ix, &steps, stored_at, channel)
      .and_then(|at| {
         match steps[at].op {
            Op::Load {
               base: RBP,
               offset,
               size: 8,
               ..
            } => Some((at, usize::try_from(offset).ok()?)),
            _ => None,
         }
      })
      .ok_or("the channel id is not loaded from the frame")?;
   let (call_at, label, name) = label_call(ix, &steps, stored_at, (loaded_at, channel))?;
   let call = steps[call_at];
   let Op::Call(setter) = call.op else {
      return Err(format!(
         "the label call at {:#x} is no direct call",
         call.at
      ));
   };
   if !rows::hookable(ix, &call) {
      return Err(format!("the label call at {:#x} cannot be hooked", call.at));
   }
   Ok(ChannelRow {
      func: func.start,
      site: call.at,
      setter,
      frame: Frame::Reg(iced_x86::Register::RBP),
      channel,
      name: usize::try_from(name).map_err(|_| "the name sits below the frame")?,
      label,
      args: render_args(ix, &steps, call_at),
      start: start_slot_call(ix, &steps, call_at, setter, label).ok(),
   })
}

const CHANNEL_BELOW_NAME: isize = 0x10;

fn stack_row(ix: &Index<'_>, func: Func<'_>) -> Found<ChannelRow> {
   let steps = func.flat_steps();
   let names = ix.text(CHANNEL_NAME_ID);
   let window = ix.isa.slot_arg(1).ok_or("no window argument register")?;
   let app = ix.isa.slot_arg(2).ok_or("no app argument register")?;
   let FrameAccesses {
      stores,
      writes,
      spills,
      calls,
   } = frame_accesses(ix, &steps, [window, app]);

   let literal_stores = stores
      .iter()
      .filter(|(_, _, val)| matches!(val, Val::Addr(target) if names.contains(target)))
      .map(|&(index, slot, _)| (index, slot))
      .collect::<Vec<_>>();
   let (name_at, name_field) = one("channel name id store", &literal_stores)?;
   let channels = stores
      .iter()
      .filter(|&&(index, slot, _)| {
         index.abs_diff(name_at) <= ID_WINDOW && slot == name_field - CHANNEL_BELOW_NAME
      })
      .filter_map(|&(index, _, val)| {
         match val {
            Val::Spilled { slot, bias: 0 } => Some((index, slot)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (stored_at, channel) = one("channel id store", &channels)?;

   let setters = calls
      .iter()
      .filter_map(|&(index, callee, sp, passed)| {
         Some((index, callee, sp, passed, label_slot(ix, callee)?))
      })
      .collect::<Vec<_>>();
   let (call_at, setter, sp_at, passed, label) = one("channel row label setter call", &setters)?;
   let call = steps[call_at];
   if call_at < stored_at || ix.function(call.at).map(|it| it.start) != Some(func.start) {
      return Err(format!(
         "the label call at {:#x} is not the row's own after the name",
         call.at
      ));
   }
   let Val::Stack(sp_at) = sp_at else {
      return Err(format!(
         "the stack pointer is lost at the label call {:#x}",
         call.at
      ));
   };
   let Some(Val::Stack(name)) = passed[2] else {
      return Err(format!(
         "the label call at {:#x} passes no name slot",
         call.at
      ));
   };
   if !passed.iter().all(|arg| matches!(arg, Some(Val::Stack(_)))) {
      return Err(format!(
         "the label call at {:#x} passes no stack slots",
         call.at
      ));
   }
   if matches!(ix.isa, Isa::X86_64 { .. }) && !rows::hookable(ix, &call) {
      return Err(format!("the label call at {:#x} cannot be hooked", call.at));
   }
   let overlaps = |slot: isize, from: usize| {
      writes.iter().any(|&(index, at, size)| {
         (from..call_at).contains(&index)
            && if size == 0 {
               at == slot
            } else {
               at < slot + 8 && slot < at + size
            }
      })
   };
   if overlaps(channel, stored_at) {
      return Err("the channel id slot changes before the label call".to_owned());
   }
   let from_sp = |slot: isize| usize::try_from(slot - sp_at).ok();
   let spill = |reg: Reg| {
      let (index, _, slot) = spills
         .iter()
         .find(|&&(index, of, _)| of == reg && index < call_at)?;
      (!overlaps(*slot, index + 1)).then_some(())?;
      from_sp(*slot)
   };
   let args = spill(window)
      .zip(spill(app))
      .map(|(window, app)| RenderArgs { window, app });
   Ok(ChannelRow {
      func: func.start,
      site: call.at,
      setter,
      frame: Frame::Stack,
      channel: from_sp(channel).ok_or("the channel id sits below the stack pointer")?,
      name: from_sp(name).ok_or("the name sits below the stack pointer")?,
      label,
      args,
      start: None,
   })
}

struct FrameAccesses {
   stores: Vec<(usize, isize, Val)>,
   writes: Vec<(usize, isize, isize)>,
   spills: Vec<(usize, Reg, isize)>,
   calls:  Vec<(usize, usize, Val, [Option<Val>; 3])>,
}

fn frame_accesses(ix: &Index<'_>, steps: &[Step], args: [Reg; 2]) -> FrameAccesses {
   let held = args.map(|reg| holders(ix.isa, steps, reg));
   let sp = usize::from(ix.isa.sp());
   let mut found = FrameAccesses {
      stores: Vec::new(),
      writes: Vec::new(),
      spills: Vec::new(),
      calls:  Vec::new(),
   };
   flow::walk(ix.isa, steps, |index, step, regs| {
      let at = |base: Reg, offset: isize| {
         match regs[usize::from(base)] {
            Val::Stack(slot) => Some(slot + offset),
            _ => None,
         }
      };
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } => {
            let Some(slot) = at(base, offset) else {
               return;
            };
            found.writes.push((index, slot, isize::from(size)));
            if let (Value::Reg(reg), 8) = (value, size) {
               found.stores.push((index, slot, regs[usize::from(reg)]));
               let spilled = args
                  .iter()
                  .zip(&held)
                  .find(|(_, mask)| mask[index] & 1 << reg != 0);
               found
                  .spills
                  .extend(spilled.map(|(&arg, _)| (index, arg, slot)));
            }
         },
         Op::StorePair {
            base, offset, size, ..
         } => {
            let write = at(base, offset).map(|slot| (index, slot, 2 * isize::from(size)));
            found.writes.extend(write);
         },
         Op::Offset { base, offset, .. } => {
            found
               .writes
               .extend(at(base, offset).map(|slot| (index, slot, 0)));
         },
         Op::Call(callee) => {
            let arg = |reg: Option<Reg>| reg.map(|reg| regs[usize::from(reg)]);
            let passed = [
               Some(regs[usize::from(ix.isa.sret())]),
               arg(ix.isa.slot_arg(0)),
               arg(ix.isa.slot_arg(1)),
            ];
            found.calls.push((index, callee, regs[sp], passed));
         },
         _ => {},
      }
   });
   found
}

fn render_args(ix: &Index<'_>, steps: &[Step], call_at: usize) -> Option<RenderArgs> {
   let spill = |arg| {
      let reg = ix.isa.arg(arg)?;
      let at = steps.iter().take(PROLOGUE).position(|step| {
         matches!(step.op, Op::Store { value: Value::Reg(r), base: RBP, size: 8, .. } if r == reg)
      })?;
      if steps[..at].iter().any(|step| step.writes & 1 << reg != 0) {
         return None;
      }
      let Op::Store { offset, .. } = steps[at].op else {
         return None;
      };
      let slot = usize::try_from(offset).ok()?;
      steps
         .get(at + 1..call_at)?
         .iter()
         .all(|step| !touches_slot(step, slot))
         .then_some(slot)
   };
   Some(RenderArgs {
      window: spill(2)?,
      app:    spill(3)?,
   })
}

fn label_call(
   ix: &Index<'_>,
   steps: &[Step],
   stored_at: usize,
   (loaded_at, slot): (usize, usize),
) -> Found<(usize, usize, isize)> {
   let setters = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(callee) => Some((at, label_slot(ix, callee)?)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (call_at, label) = one("channel row label setter call", &setters)?;
   if call_at < stored_at {
      return Err(format!(
         "the label is set at {:#x}, before the name",
         steps[call_at].at
      ));
   }
   let call = steps[call_at];
   let args = (0..3)
      .map(|arg| {
         ix.isa
            .arg(arg)
            .and_then(|reg| frame_arg(ix, steps, call_at, reg))
      })
      .collect::<Option<Vec<_>>>()
      .ok_or_else(|| format!("the label call at {:#x} passes no frame slots", call.at))?;
   let first = ix.isa.arg(0).ok_or("no first argument register")?;
   let built = (stored_at + 1..call_at)
      .any(|at| flow::calls(&steps[at]) && frame_arg(ix, steps, at, first) == Some(args[2]));
   if !built {
      return Err(format!(
         "the label call at {:#x} is not handed the name",
         call.at
      ));
   }
   if let Some(step) = steps[loaded_at + 1..call_at]
      .iter()
      .find(|step| touches_slot(step, slot))
   {
      return Err(format!("the channel id slot changes at {:#x}", step.at));
   }
   Ok((call_at, label, args[2]))
}

fn setter_of(ix: &Index<'_>, steps: &[Step], at: usize, reg: Reg) -> Option<usize> {
   let bit = 1 << reg;
   let clobbered = ix.isa.caller_saved() & bit != 0;
   (at.saturating_sub(TRACE)..at).rev().find_map(|before| {
      let step = &steps[before];
      if flow::calls(step) && clobbered {
         return Some(None);
      }
      (step.writes & bit != 0).then_some(Some(before))
   })?
}

fn frame_arg(ix: &Index<'_>, steps: &[Step], at: usize, reg: Reg) -> Option<isize> {
   let set = setter_of(ix, steps, at, reg)?;
   match steps[set].op {
      Op::Offset {
         base: RBP, offset, ..
      } => Some(offset),
      Op::Move { src, .. } => {
         match steps[setter_of(ix, steps, set, src)?].op {
            Op::Offset {
               base: RBP, offset, ..
            } => Some(offset),
            _ => None,
         }
      },
      _ => None,
   }
}

fn touches_slot(step: &Step, slot: usize) -> bool {
   let Ok(slot) = isize::try_from(slot) else {
      return true;
   };
   match step.op {
      Op::Store {
         base: RBP,
         offset,
         size,
         ..
      } => offset < slot + 8 && slot < offset + isize::from(size),
      Op::StorePair {
         base: RBP,
         offset,
         size,
         ..
      } => offset < slot + 8 && slot < offset + 2 * isize::from(size),
      Op::Offset {
         base: RBP, offset, ..
      } => offset == slot,
      _ => false,
   }
}

fn label_slot(ix: &Index<'_>, setter: usize) -> Option<usize> {
   let func = ix.func(setter).ok()?;
   if func.size() > MAX_LABEL_SETTER {
      return None;
   }
   let named = func.flat_steps().iter().any(|step| {
      let (Op::Addr { target, .. } | Op::Global { target, .. }) = step.op else {
         return false;
      };
      ix.location_at(target)
         .is_some_and(|location| ix.str_of(location.file).ends_with(LIST_ITEM_SOURCE))
   });
   if !named {
      return None;
   }
   if ix.isa != (Isa::X86_64 { win64: true }) {
      return item_field(ix, &func);
   }
   win64_field(ix, &func).map(|setter| setter.field)
}

struct SetterField {
   field: usize,
   drop:  Option<usize>,
}

fn win64_field(ix: &Index<'_>, func: &Func<'_>) -> Option<SetterField> {
   let steps = func.steps();
   if !returns_sret(ix, &steps) {
      return None;
   }
   let item = ix.isa.arg(1)?;
   let saves = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Reg(reg),
               base,
               offset,
               size: 8,
            } if reg == item => Some((base, offset)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (base, offset) = one("saved list item", &saves).ok()?;
   let mut fields = steps
      .windows(2)
      .enumerate()
      .filter_map(|(at, pair)| {
         match (pair[0].op, pair[1].op) {
            (
               Op::Load {
                  reg,
                  base: from,
                  offset: slot,
                  size: 8,
               },
               Op::Offset {
                  base: field_of,
                  offset: field,
                  ..
               },
            ) if from == base && slot == offset && field_of == reg => {
               Some((at + 1, usize::try_from(field).ok()?))
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   fields.dedup_by_key(|&mut (_, field)| field);
   let (at, field) = one("list item field", &fields).ok()?;
   let drop = steps[at + 1..].iter().find_map(|step| {
      match step.op {
         Op::Call(callee) => Some(callee),
         _ => None,
      }
   });
   Some(SetterField { field, drop })
}

pub fn channel_row_start(ix: &Index<'_>) -> Found<StartSlot> {
   let row = channel_row(ix)?;
   let steps = ix.func(row.func)?.steps();
   let label_at = steps
      .iter()
      .position(|step| step.at == row.site)
      .ok_or("the label call is not in the row")?;
   start_slot_call(ix, &steps, label_at, row.setter, row.label)
}

fn start_slot_call(
   ix: &Index<'_>,
   steps: &[Step],
   label_at: usize,
   label_setter: usize,
   label: usize,
) -> Found<StartSlot> {
   let func = ix.func(label_setter)?;
   let element_drop = win64_field(ix, &func)
      .and_then(|setter| setter.drop)
      .ok_or("the label setter's drop is not found")?;
   let calls = steps[label_at + 1..]
      .iter()
      .filter_map(|step| {
         let Op::Call(callee) = step.op else {
            return None;
         };
         let func = ix.func(callee).ok()?;
         if func.size() > MAX_LABEL_SETTER {
            return None;
         }
         let setter = win64_field(ix, &func)?;
         (setter.drop == Some(element_drop) && setter.field != label)
            .then_some((*step, setter.field))
      })
      .collect::<Vec<_>>();
   let (call, slot) = one("channel row start slot setter call", &calls)?;
   if !rows::hookable(ix, &call) {
      return Err(format!(
         "the start slot call at {:#x} cannot be hooked",
         call.at
      ));
   }
   Ok(StartSlot {
      site: call.at,
      slot,
   })
}

fn returns_sret(ix: &Index<'_>, steps: &[Step]) -> bool {
   let rets = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| step.op == Op::Ret)
      .map(|(at, _)| at)
      .collect::<Vec<_>>();
   let Ok(ret) = one("label setter ret", &rets) else {
      return false;
   };
   let sret = ix.isa.sret();
   let Some(returned) = setter_of(ix, steps, ret, ix.isa.ret()) else {
      return false;
   };
   let Op::Move { src: kept, .. } = steps[returned].op else {
      return false;
   };
   setter_of(ix, steps, returned, kept).is_some_and(
      |saved| matches!(steps[saved].op, Op::Move { dst, src } if dst == kept && src == sret),
   )
}

fn item_field(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   let steps = func.flat_steps();
   let held = holders(ix.isa, &steps, ix.isa.slot_arg(0)?);
   let mut fields = steps
      .iter()
      .zip(&held)
      .filter_map(|(step, mask)| {
         match step.op {
            Op::Offset { base, offset, .. } if mask & 1 << base != 0 && offset > 0 => {
               usize::try_from(offset).ok()
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   fields.sort_unstable();
   fields.dedup();
   one("list item label field", &fields).ok()
}
