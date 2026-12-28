use iced_x86::Mnemonic;

use crate::{
   Found,
   index::{
      Body,
      Func,
      Funcs,
      Index,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::CodePatch,
   pick::Pick,
};

mod row;
mod toolbar;

pub use row::{
   ChannelRow,
   Naming,
   RenderArgs,
   RowState,
   StartSlot,
   channel_row,
   channel_row_start,
};
pub(crate) use toolbar::inline_move;
pub use toolbar::{
   ChannelToolbar,
   channel_toolbar,
};

const SIDEBAR_RESIZE: &[u8] = b"sidebar_resize::SidebarResize";
const SIDEBAR_HANDLE_ID: &[u8] = b"channel-sidebar-resize";
const SMALL: usize = 0x60;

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
   let width = width_getter(ix)?;
   let (publishes, columns) = width_callers(ix, &width);
   let publish = publishes.into_iter().single("sidebar width publish")?;
   let column = columns.into_iter().single("sidebar column width")?;
   let steps = column.steps();
   let reads_width = |step: &&Step| {
      let callee = step.op.callee();
      callee.and_then(|callee| column.through_outlined(callee)) == Some(width.start)
   };
   let column_site = steps.iter().find(reads_width);
   let column_site =
      column_site.ok_or_else(|| format!("{column:?} never calls the sidebar width"))?;
   let rail = callees(&column)
      .into_iter()
      .skip_while(|&callee| callee != width.start)
      .nth(1);
   let rail = rail.ok_or_else(|| format!("{column:?} calls nothing after the sidebar width"))?;
   if ix.func(rail)?.size() > SMALL {
      return Err(format!(
         "the sidebar rail width {rail:#x} is no small function"
      ));
   }
   let (workspace_site, gate) = match inlined_publish(ix, publish.start, width.start)? {
      Some((site, gate)) => (Some(site), gate),
      None => (None, covered(ix, publish.start)?),
   };
   Ok(ChannelSidebar {
      width: width.start,
      column: column.start,
      column_site: column_site.at,
      publish: publish.start,
      workspace_site,
      rail,
      gate,
   })
}

fn width_getter<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let named = ix.literal(SIDEBAR_RESIZE);
   let thin = named.iter().filter(|func| func.size() <= SMALL / 4);
   let through = thin.flat_map(|func| func.callers().starts());
   let reads = ix.funcs(through.chain(named.starts()));
   let wraps_read = |func: &Func<'_>| {
      let reads_state = matches!(callees(func)[..], [read] if reads.starts_with(read));
      func.size() <= SMALL && reads_state && straight(func)
   };
   let widths = reads.callers().filter(wraps_read);
   let is_shared = |func: &Func<'_>| {
      let (publishes, columns) = width_callers(ix, func);
      match (&publishes[..], &columns[..]) {
         ([_], [column]) => straight(column) && callees(column).len() == 2,
         _ => false,
      }
   };
   let widths = if widths.iter().any(is_shared) {
      widths
   } else {
      named.filter(is_shared)
   };
   widths.one("sidebar width getter")
}

fn callees(func: &Func<'_>) -> Vec<usize> {
   let steps = func.flat_steps().into_iter();
   steps.filter_map(|step| step.op.callee()).collect()
}

fn straight(func: &Func<'_>) -> bool {
   let steps = func.flat_steps();
   let turns = |step: &Step| matches!(step.op, Op::Branch(_) | Op::Jump(_));
   steps.last().is_some_and(|step| step.op == Op::Ret) && !steps.iter().any(turns)
}

fn width_callers<'ix>(ix: &Index<'_>, width: &Func<'ix>) -> (Vec<Func<'ix>>, Vec<Func<'ix>>) {
   let callers = width.callers().filter(|func| func.size() <= SMALL);
   let publishes = |func: &Func<'_>| publishes_width(ix, func.flat_steps(), width.start).is_some();
   callers.into_iter().partition(publishes)
}

fn publishes_width(ix: &Index<'_>, steps: Vec<Step>, width: usize) -> Option<usize> {
   const REACH: usize = 3;
   let body = Body::new(ix, steps);
   let mut behind = None;
   body.calls().find_map(|(line, callee)| {
      if callee == width {
         behind = Some(0);
         return None;
      }
      let passed = behind.as_mut().filter(|passed| **passed < REACH)?;
      *passed += 1;
      let takes_state = [2, 3]
         .into_iter()
         .any(|index| matches!(line.arg(index), Val::Stack(_)));
      takes_state.then_some(line.step.at)
   })
}

fn handle_id_load(ix: &Index<'_>) -> Found<usize> {
   ix.text_uses(SIDEBAR_HANDLE_ID)
      .single("load of the sidebar handle id")
}

fn inlined_publish(
   ix: &Index<'_>,
   publish: usize,
   width: usize,
) -> Found<Option<(usize, HandleGate)>> {
   let Some(render) = ix.function(handle_id_load(ix)?) else {
      return Ok(None);
   };
   let calls = render.calls();
   if calls.contains(&publish) || !calls.contains(&width) {
      return Ok(None);
   }
   let steps = render.steps();
   let sites = steps.iter().filter(|step| step.op == Op::Call(width));
   let site = sites
      .map(|step| step.at)
      .single("sidebar width call in the workspace")?;
   let published = publishes_width(ix, steps.clone(), width)
      .ok_or_else(|| format!("{render:?} reads the width at {site:#x} but never publishes it"))?;
   let gate = field_gate(ix, &steps, published)
      .ok_or_else(|| format!("no sidebar handle flag is tested after {published:#x}"))??;
   Ok(Some((site, HandleGate::Field(gate))))
}

fn covered(ix: &Index<'_>, publish: usize) -> Found<HandleGate> {
   const REACH: usize = 0x400;
   let around = |site: usize| {
      ix.function(site)
         .ok_or_else(|| format!("{site:#x} for the sidebar handle is in no function"))
   };
   let mut load = handle_id_load(ix)?;
   let mut render = around(load)?;
   if !render.calls().contains(&publish)
      && let [site] = ix.call_sites(render.start)[..]
   {
      (load, render) = (site, around(site)?);
   }
   let steps = render.steps();
   let calls = steps.iter().filter_map(|step| {
      let callee = render.through_outlined(step.op.callee()?)?;
      Some((step.at, callee))
   });
   let mut calls = calls.skip_while(|&(_, callee)| callee != publish);
   let (published, _) = calls
      .next()
      .ok_or_else(|| format!("{render:?} loads the sidebar handle id but never publishes"))?;
   if let Some(patch) = field_gate(ix, &steps, published) {
      return patch.map(HandleGate::Field);
   }
   let (site, covered) = calls
      .next()
      .ok_or("nothing is called after the sidebar width publish")?;
   if !(site..site + REACH).contains(&load) {
      return Err(format!(
         "the sidebar handle id loads at {load:#x}, not just past {site:#x}"
      ));
   }
   let callers = ix.func(covered)?.callers();
   let in_render = |caller: &Func<'_>| {
      let outer = caller.callers().starts();
      caller.start == render.start || outer == [render.start]
   };
   let is_shared = |callers: &Funcs<'_>| !callers.iter().all(in_render);
   if !matches!(ix.isa, Isa::X86_64 { .. }) && is_shared(&callers) {
      return Err(format!(
         "{} functions ask the sidebar handle gate {covered:#x}",
         callers.len()
      ));
   }
   Ok(HandleGate::Call { covered, site })
}

fn kept_frame(isa: Isa, steps: &[Step]) -> Reg {
   let sp = isa.sp();
   let points_down = matches!(isa, Isa::X86_64 { .. });
   let frame = steps.iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == sp => Some(dst),
         Op::Offset { reg, base, .. } if points_down && base == sp => Some(reg),
         _ => None,
      }
   });
   let restores = |step: &Step| {
      let mut loads = step.op.loads();
      loads.any(|(_, from)| from.base == sp) || matches!(step.native, Native::X86(Mnemonic::Pop))
   };
   let is_kept = |&reg: &Reg| {
      let writes = steps
         .iter()
         .filter(|step| step.sets(reg) && !restores(step));
      writes.count() == 1
   };
   frame.filter(is_kept).unwrap_or(sp)
}

fn field_gate(ix: &Index<'_>, steps: &[Step], published: usize) -> Option<Found<CodePatch>> {
   const REACH: usize = 6;
   let frame = [ix.isa.sp(), kept_frame(ix.isa, steps)];
   let compares = matches!(ix.isa, Isa::X86_64 { .. });
   let after = steps.iter().position(|step| step.at == published)? + 1;
   let next = steps.get(after..after + REACH)?;
   let next = &next[..next.iter().position(flow::calls).unwrap_or(REACH)];
   let (at, flag) = next.iter().enumerate().find_map(|(at, step)| {
      let flag = if compares {
         let (flag, value) = step.op.compares()?;
         (flag.size == 1 && value == 0).then_some(flag)?
      } else {
         step.op.load()?.1
      };
      frame.contains(&flag.base).then_some((at, flag))
   })?;
   let reach = if compares { 1 } else { REACH };
   let mut tests = next[at + 1..].iter().take(reach);
   let branch = tests.find(|step| step.op.is_branch())?;
   Some(
      loaded_flag(steps, frame, flag.offset).and_then(|(held, load)| {
         if compares {
            return never_equal(ix, &next[at], branch);
         }
         let set = 0x5280_0020 | u32::from(held);
         CodePatch::at(ix, load, &set.to_le_bytes())
      }),
   )
}

fn loaded_flag(steps: &[Step], frame: [Reg; 2], flag: isize) -> Found<(Reg, usize)> {
   const REACH: usize = 3;
   let stores = steps.iter().enumerate().filter_map(|(at, step)| {
      let (value, into) = step.op.store()?;
      (frame.contains(&into.base) && into.offset == flag).then_some((at, value))
   });
   let (at, Value::Reg(held)) = stores.single("store of the sidebar handle flag")? else {
      return Err("the sidebar handle flag is a constant".to_owned());
   };
   let reads_flag = |step: &&Step| {
      let read = step.op.load();
      read.is_some_and(|(reg, from)| {
         reg == held && from == Place::byte(from.base, from.offset) && !frame.contains(&from.base)
      })
   };
   let mut before = steps[at.saturating_sub(REACH)..at].iter().rev();
   let load = before.find(reads_flag);
   let load = load.ok_or("the sidebar handle flag is no byte the render loaded")?;
   Ok((held, load.at))
}

fn never_equal(ix: &Index<'_>, compare: &Step, branch: &Step) -> Found<CodePatch> {
   const CMP_BYTE: u8 = 0x80;
   const NO_FLAG: u8 = 2;
   if !matches!(branch.native, Native::X86(Mnemonic::Je | Mnemonic::Jne)) {
      return Err(format!("the branch {:#x} is no je or jne", branch.at));
   }
   let code = ix.image.read(compare.at, usize::from(compare.len));
   let code = code.ok_or_else(|| format!("{:#x} is unmapped", compare.at))?;
   let is_prefix = |byte: &&u8| **byte & 0xF0 == 0x40;
   let opcode = code.iter().find(|byte| !is_prefix(byte));
   if opcode != Some(&CMP_BYTE) || code.last() != Some(&0) {
      return Err(format!(
         "the test {:#x} compares no byte with 0",
         compare.at
      ));
   }
   CodePatch::at(ix, compare.end() - 1, &[NO_FLAG])
}
