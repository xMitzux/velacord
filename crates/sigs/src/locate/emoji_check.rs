use super::arguments_on_stack;
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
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
pub struct EmojiRule {
   pub func:    usize,
   pub wants:   usize,
   pub context: usize,
   pub args:    usize,
}

impl EmojiRule {
   fn of(func: &Func<'_>, wants: isize, context: usize, args: usize) -> Found<Self> {
      let wants = usize::try_from(wants);
      Ok(Self {
         func: func.start,
         wants: wants.map_err(|_| format!("{func:?} reads before the emoji context"))?,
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

pub fn emoji_check(ix: &CodeMap<'_>) -> Found<EmojiRule> {
   const FRAME: usize = 2;
   const HEAD: usize = 8;
   let context = ix.isa.takes(1)?;
   let first_read = |head: &[Step]| {
      let (_, from) = ix.behind_frame(head).first()?.op.load()?;
      ((from.base, from.size) == (context, 1)).then_some(from.disp)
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
         let wants = read.ok_or_else(|| format!("{func:?} reads no emoji context"))?;
         EmojiRule::of(&func, wants, 1, 2)
      },
      Err(err) => inlined(ix).map_err(|inlined| format!("{err}, {inlined}")),
   }
}

struct Read {
   at:   usize,
   base: Reg,
   disp: isize,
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
         disp: from.disp,
      })
   })?;
   let near = &steps[read.at..steps.len().min(test + NEAR)];
   near.iter().any(answers).then_some(read)
}

fn inlined(ix: &CodeMap<'_>) -> Found<EmojiRule> {
   const ARGUMENT_LIMIT: usize = 8;
   let users = ix.source("expressions/src/autocomplete.rs");
   let callees = users.iter().flat_map(Func::calls).settled().into_iter();
   let funcs = callees.filter_map(|callee| ix.func(callee).ok());
   let reads = funcs.filter_map(|func| {
      let steps = func.plain_steps();
      let read = read_before_test(&steps)?;
      Some((func, steps, read))
   });
   let (func, steps, read) = reads.single("emoji check without a function of its own")?;
   let holds_context = |index: &usize| {
      ix.isa.arg(*index).is_some_and(|arg| {
         let copies = RegSet::along(ix.isa, &steps[..=read.at], arg);
         copies.last().is_some_and(|copies| copies.has(read.base))
      })
   };
   let context = (0..ARGUMENT_LIMIT).find(holds_context);
   let context = context.ok_or_else(|| format!("{func:?} reads no emoji context it was given"))?;
   let args = arguments_on_stack(ix, &func).unwrap_or_else(|| ix.isa.arg_regs());
   if args > ARGUMENT_LIMIT {
      return Err(format!("{func:?} takes {args} arguments"));
   }
   EmojiRule::of(&func, read.disp, context, args)
}
