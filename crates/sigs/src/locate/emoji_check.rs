use super::stack_arity;
use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      RegSet,
      Step,
   },
   pick::Pick,
};

const EXTERNAL: u64 = 14;
const ALLOWED: u64 = 3;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmojiCheck {
   pub func:      usize,
   pub intention: usize,
   pub context:   usize,
   pub args:      usize,
}

impl EmojiCheck {
   fn of(func: &Func<'_>, intention: isize, context: usize, args: usize) -> Found<Self> {
      let intention = usize::try_from(intention);
      Ok(Self {
         func: func.start,
         intention: intention.map_err(|_| format!("{func:?} reads before the emoji context"))?,
         context,
         args,
      })
   }
}

const fn compares(step: &Step) -> bool {
   matches!(step.op, Op::Cmp {
      value: EXTERNAL,
      ..
   })
}

const fn answers(step: &Step) -> bool {
   matches!(step.op, Op::Imm { value: ALLOWED, .. })
}

pub fn emoji_check(ix: &Index<'_>) -> Found<EmojiCheck> {
   const FRAME: usize = 2;
   const HEAD: usize = 8;
   let context = ix.isa.takes(1)?;
   let first_read = |head: &[Step]| {
      let (_, from) = ix.behind_frame(head).first()?.op.load()?;
      ((from.base, from.size) == (context, 1)).then_some(from.offset)
   };
   let checks = ix.heads(FRAME + 1, |head| first_read(head).is_some());
   let checks = checks.filter(|func| {
      let head = func.head(FRAME + HEAD);
      let head = ix.behind_frame(&head).iter().take(HEAD).skip(1);
      let has = |wanted: &dyn Fn(&Step) -> bool| head.clone().any(wanted);
      has(&compares)
         && has(&answers)
         && has(&|step| step.op == Op::Ret)
         && has(&|step| step.op.is_branch())
   });
   match checks.one("emoji check") {
      Ok(func) => {
         let read = first_read(&func.head(FRAME + 1));
         let intention = read.ok_or_else(|| format!("{func:?} reads no emoji context"))?;
         EmojiCheck::of(&func, intention, 1, 2)
      },
      Err(err) if cfg!(desktop_locators) => {
         inlined(ix).map_err(|inlined| format!("{err}, {inlined}"))
      },
      Err(err) => Err(err),
   }
}

struct Read {
   at:     usize,
   base:   Reg,
   offset: isize,
}

fn read_before_test(steps: &[Step]) -> Option<Read> {
   const NEAR: usize = 6;
   let test = steps.iter().position(compares)?;
   let mut before = (test.saturating_sub(NEAR)..test).rev();
   let read = before.find_map(|at| {
      let (_, from) = steps[at].op.load().filter(|(_, from)| from.size == 1)?;
      Some(Read {
         at,
         base: from.base,
         offset: from.offset,
      })
   })?;
   let near = &steps[read.at..steps.len().min(test + NEAR)];
   near.iter().any(answers).then_some(read)
}

fn inlined(ix: &Index<'_>) -> Found<EmojiCheck> {
   const MOST_ARGS: usize = 8;
   let users = ix.source("expressions/src/autocomplete.rs");
   let callees = users.iter().flat_map(Func::calls).settled().into_iter();
   let funcs = callees.filter_map(|callee| ix.func(callee).ok());
   let reads = funcs.filter_map(|func| {
      let steps = func.flat_steps();
      let read = read_before_test(&steps)?;
      Some((func, steps, read))
   });
   let (func, steps, read) = reads.single("inlined emoji check")?;
   let holds_context = |index: &usize| {
      ix.isa.arg(*index).is_some_and(|arg| {
         let copies = RegSet::along(ix.isa, &steps[..=read.at], arg);
         copies.last().is_some_and(|copies| copies.has(read.base))
      })
   };
   let context = (0..MOST_ARGS).find(holds_context);
   let context = context.ok_or_else(|| format!("{func:?} reads no emoji context it was given"))?;
   let args = stack_arity(ix, &func).unwrap_or_else(|| ix.isa.arg_regs());
   if args > MOST_ARGS {
      return Err(format!("{func:?} takes {args} arguments"));
   }
   EmojiCheck::of(&func, read.offset, context, args)
}
