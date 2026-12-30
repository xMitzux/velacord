use iced_x86::{
   Mnemonic,
   OpKind,
};

use crate::{
   index::{
      BlockCopy,
      Body,
      CodeMap,
      Func,
      Line,
      Op,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::rows::same_body,
   pick::Pick,
};

const SMALLEST_ITEM: usize = 0x100;

#[derive(Clone, Copy)]
pub(super) struct Push {
   pub start: usize,
   pub item:  usize,
}

pub(super) fn copied_item(ix: &CodeMap<'_>, push: &Func<'_>) -> Option<usize> {
   let body = push.flat_body();
   let mut sizes = body.copies(ix).map(|copy| copy.len);
   sizes.find(|&len| len >= SMALLEST_ITEM)
}

pub(super) fn any_calls(body: &Body) -> Vec<Line<'_>> {
   body.lines().filter(|line| flow::calls(line.step)).collect()
}

fn until_ret(func: &Func<'_>) -> Body {
   let steps = func.until_ret().unwrap_or_else(|| func.plain_steps());
   Body::new(func.index(), steps)
}

pub(super) fn grower<'ix>(
   ix: &'ix CodeMap<'ix>,
   push: &Func<'_>,
   item: usize,
) -> Option<Func<'ix>> {
   let body = until_ret(push);
   let first = body.lines().find(|line| flow::calls(line.step))?;
   let grow = first.op().callee()?;
   ix.func(grow).ok().filter(|grow| grows_by(grow, item))
}

fn grows_by(grow: &Func<'_>, item: usize) -> bool {
   const LONGEST: usize = 0x80;
   let item = item as u64;
   grow.size() <= LONGEST
      && grow.plain_steps().iter().any(|step| {
         let stored = step.op.store().map(|(value, _)| value);
         stored == Some(Value::Imm(item))
            || step.op.constant().is_some_and(|(_, value)| value == item)
      })
}

pub(super) fn inlined_growth(
   ix: &CodeMap<'_>,
   body: &Body,
   after: Option<usize>,
   least: usize,
) -> Option<(usize, usize)> {
   let calls = any_calls(body);
   let grown = calls.windows(2).enumerate().filter_map(|(index, pair)| {
      let grow = pair[0].op().callee()?;
      let copy = pair[1]
         .copies(ix)
         .filter(|copy| copy.len >= SMALLEST_ITEM)?;
      let before = index
         .checked_sub(1)
         .and_then(|before| calls[before].op().callee());
      let follows = after.is_none() || after == before;
      let fits = follows && !matches!(copy.to, Val::Stack(_));
      let func = ix.func(grow).ok().filter(|_| fits)?;
      grows_by(&func, copy.len).then_some((grow, copy.len))
   });
   let grown = grown.collect::<Vec<_>>();
   let grow = grown.iter().map(|&(grow, _)| grow).commonest(least)?;
   grown.into_iter().find(|&(func, _)| func == grow)
}

pub(super) fn inlined_push(
   ix: &CodeMap<'_>,
   body: &Body,
   after: Option<usize>,
   least: usize,
) -> Option<Push> {
   const LONGEST: usize = 0x80;
   let (grow, item) = inlined_growth(ix, body, after, least)?;
   let only_grows = |func: &Func<'_>| {
      let body = until_ret(func);
      let Some(copy) = body.copies(ix).lone() else {
         return false;
      };
      let calls = any_calls(&body);
      let makes_room = |line: &Line<'_>| line.op().callee() == Some(grow);
      copy.len == item
         && !matches!(copy.from, Val::Stack(_))
         && calls
            .first()
            .is_some_and(|first| makes_room(first) && first.at < copy.at)
         && calls
            .iter()
            .all(|line| makes_room(line) || line.at == copy.at)
   };
   let callers = ix.func(grow).ok()?.plain_callers();
   let mut pushes = callers
      .filter(|func| func.size() <= LONGEST && only_grows(func))
      .starts();
   if pushes.is_empty() {
      pushes = optional_pushes(ix, item);
   }
   let &start = pushes.first()?;
   let alike = pushes.iter().all(|&push| same_body(ix, start, push));
   alike.then_some(Push { start, item })
}

fn optional_pushes(ix: &CodeMap<'_>, item: usize) -> Vec<usize> {
   const HEAD: usize = 40;
   const LONGEST: usize = 0xC0;
   const TAG: usize = 8;
   let Some(len) = ix.isa.arg(2) else {
      return Vec::new();
   };
   let rest = item - TAG;
   let copies_rest = Op::Imm {
      reg:   len,
      value: rest as u64,
   };
   let candidates = ix.heads(HEAD, |head| head.iter().any(|step| step.op == copies_rest));
   let pushes = candidates
      .filter(|func| func.size() <= LONGEST && pushes_optional(ix, &until_ret(func), item, rest));
   pushes.starts()
}

fn pushes_optional(ix: &CodeMap<'_>, body: &Body, item: usize, rest: usize) -> bool {
   const ABSENT: i64 = -2;
   let calls = any_calls(body);
   let [reserve, copy] = calls[..] else {
      return false;
   };
   let copies = body.copies(ix).collect::<Vec<_>>();
   let [BlockCopy { at, len, .. }] = copies[..] else {
      return false;
   };
   let (before, between) = (&body.steps[..reserve.at], &body.steps[reserve.at..copy.at]);
   let reads_tag = before.iter().any(|step| {
      step
         .op
         .loads_word()
         .is_some_and(|(_, from)| Some(from.base) == ix.isa.arg(1) && from.disp == 0)
   });
   let checks_absent = before.iter().filter_map(|step| ix.x86(step)).any(|insn| {
      insn.mnemonic() == Mnemonic::Cmp
         && insn.op1_kind() == OpKind::Immediate8to64
         && insn.immediate(1).cast_signed() == ABSENT
   });
   let strides = between.iter().filter_map(|step| ix.x86(step)).any(|insn| {
      insn.mnemonic() == Mnemonic::Imul && insn.op_count() == 3 && insn.immediate(2) == item as u64
   });
   let stores_tag = between.iter().any(|step| {
      step
         .op
         .stores_word()
         .is_some_and(|(_, into)| into.disp == -8)
   });
   (at, len) == (copy.at, rest) && reads_tag && checks_absent && strides && stores_tag
}
