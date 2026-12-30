use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      Place,
      Step,
   },
   locate::check_entry_for_hook,
   pick::Pick,
};

pub const TEXT_MESSAGE_TAG: u64 = 2;
pub const DISPATCH_SLOT: usize = 0x20;

const LIST_PTR: isize = 0x10;
const LIST_LEN: isize = 0x18;
const HEAD: usize = 24;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DispatchWatch {
   pub register: usize,
   pub lock:     isize,
}

pub fn dispatch_watch(ix: &CodeMap<'_>) -> Found<DispatchWatch> {
   let locks = observer_locks(ix)?;
   let lock_of = |step: &Step| {
      let disp = match step.op {
         Op::Offset { disp, .. } | Op::Load { disp, .. } => disp,
         Op::Imm { value, .. } => isize::try_from(value).ok()?,
         _ => return None,
      };
      locks.contains(&disp).then_some(disp)
   };
   let opens = ix.heads(HEAD, |head| head.iter().any(|step| lock_of(step).is_some()));
   let pushes = opens.iter().filter_map(|func| {
      let steps = func.steps();
      let lock = steps.iter().find_map(lock_of)?;
      let mut stores = steps.iter().filter_map(|step| step.op.store());
      let grows = stores.any(|(_, place)| {
         place.base != ix.isa.sp() && place == Place::word(place.base, lock + LIST_LEN)
      });
      (grows && registers_many(ix, func)).then_some((func.start, lock))
   });
   let mut found = pushes.collect::<Vec<_>>();
   let known = found.clone();
   found.retain(|&(_, lock)| known.iter().filter(|other| other.1 == lock).count() == 1);
   if found.is_empty() {
      let locked = ix.heads(HEAD, |head| {
         head.iter().any(|step| matches!(step.op, Op::Atomic { .. }))
      });
      let locked = locked
         .iter()
         .filter_map(|func| Some((func.start, behind_client(ix, func)?)));
      found.extend(locked);
   }
   let (register, lock) = found.into_iter().single("signing up to watch dispatches")?;
   check_entry_for_hook(ix, register)?;
   Ok(DispatchWatch { register, lock })
}

fn observer_locks(ix: &CodeMap<'_>) -> Found<Vec<isize>> {
   const PANIC: &[u8] = b"dispatch observer panicked";
   let texts = ix.text(PANIC).into_iter();
   let ends = |at: &usize| {
      ix.bytes(at + PANIC.len())
         .is_some_and(|[next]: [u8; 1]| next != b' ')
   };
   let text = texts
      .filter(ends)
      .single("a watcher of dispatches that crashed")?;
   let fans = ix.funcs(ix.uses(text));
   let own = fans
      .iter()
      .flat_map(|func| locks_of_list(&func.steps()))
      .settled();
   if !own.is_empty() {
      return Ok(own);
   }
   let callers = fans.iter().flat_map(Func::callers);
   let callers = callers.map(|caller| caller.steps()).collect::<Vec<_>>();
   let calls_fan = |step: &Step| {
      step
         .op
         .callee()
         .is_some_and(|callee| fans.starts_with(callee))
   };
   let before = callers.iter().filter_map(|steps| {
      let call = steps.iter().rposition(calls_fan)?;
      Some(locks_of_list(&steps[..call]))
   });
   let before = before.flatten().settled();
   if !before.is_empty() {
      return Ok(before);
   }
   Ok(callers
      .iter()
      .flat_map(|steps| locks_of_list(steps))
      .settled())
}

fn locks_of_list(steps: &[Step]) -> Vec<isize> {
   let mut named = Vec::new();
   let mut locks = Vec::new();
   for (step, next) in steps.iter().zip(steps.iter().skip(1)) {
      let loads = step.op.load().zip(next.op.load());
      if let Some(((data, ptr), (_, len))) = loads {
         let lock = ptr.disp - LIST_PTR;
         let list = ptr == Place::word(ptr.base, lock + LIST_PTR)
            && len == Place::word(ptr.base, lock + LIST_LEN);
         if list && lock > 0 && data != ptr.base && named.contains(&lock) {
            locks.push(lock);
         }
      }
      if let Op::Offset { disp, .. } | Op::Load { disp, .. } = step.op {
         named.push(disp);
      }
   }
   locks
}

fn behind_client(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<isize> {
   let body = Body::given(ix, func.steps(), &[(ix.isa.arg(0)?, 0)]);
   let (mut locks, mut stores) = (Vec::new(), Vec::new());
   for line in body.lines() {
      let (base, disp, list) = match (line.op(), line.op().store()) {
         (Op::Atomic { base, disp }, _) => (base, disp, &mut locks),
         (_, Some((_, place))) if place.size == 8 => (place.base, place.disp, &mut stores),
         _ => continue,
      };
      if let Some((0, field)) = line.reg(base).read_from_given() {
         list.push(field + disp);
      }
   }
   let lock = locks.into_iter().settled().into_iter().lone()?;
   (lock > 0 && stores.contains(&(lock + LIST_LEN)) && registers_many(ix, func)).then_some(lock)
}

fn registers_many(ix: &CodeMap<'_>, register: &Func<'_>) -> bool {
   const REACH: usize = 16;
   const LEAST: usize = 10;
   let Some(table) = ix.isa.arg(2) else {
      return false;
   };
   let observers = register.plain_call_places().into_iter().filter_map(|site| {
      let steps = ix.function(site)?.steps();
      let at = steps.iter().position(|step| step.at == site)?;
      let mut before = steps[..at].iter().rev().take(REACH);
      before.find_map(|step| step.op.address().filter(|&(reg, _)| reg == table))
   });
   observers.settled().len() >= LEAST
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GatewaySend {
   pub slots: Vec<usize>,
   pub send:  usize,
   pub sent:  u64,
}

const START_SEND: usize = 4 * 8;

pub fn send(ix: &CodeMap<'_>) -> Found<GatewaySend> {
   let (vtable, start_send_fn, tag_for_ok) = socket_sink(ix)?;
   let slots = ix.image.words_leading_to(start_send_fn).into_iter();
   let shared = slots.filter(|slot| {
      let table = slot.checked_sub(START_SEND);
      table.and_then(|table| sink_send(ix, table)) == Some(start_send_fn)
   });
   Ok(GatewaySend {
      slots: shared.chain([vtable + START_SEND]).settled(),
      send:  start_send_fn,
      sent:  tag_for_ok,
   })
}

fn socket_sink(ix: &CodeMap<'_>) -> Found<(usize, usize, u64)> {
   let texts = ix
      .text(b"gateway connect adopted the early socket")
      .into_iter();
   let opens = ix.funcs(ix.uses(texts.single("where the gateway is adopted")?));
   let panics = ix.text(b"assertion failed: this.state.is_none()");
   let addresses = |func: &Func<'_>| {
      let steps = func.steps().into_iter();
      steps
         .filter_map(|step| Some(step.op.address()?.1))
         .collect::<Vec<_>>()
   };
   let tables = opens.iter().flat_map(addresses).settled().into_iter();
   let sinks = tables.filter_map(|vtable| {
      let send = ix.func(sink_send(ix, vtable)?).ok()?;
      let asserts = addresses(&send).iter().any(|at| panics.contains(at));
      asserts.then(|| Some((vtable, send.start, tag_for_ok(ix, &send)?)))?
   });
   let mut sinks = sinks.collect::<Vec<_>>();
   sinks.dedup_by_key(|&mut (_, send, _)| send);
   sinks.into_iter().single("SocketSink vtable")
}

fn tag_for_ok(ix: &CodeMap<'_>, send: &Func<'_>) -> Option<u64> {
   const FIRST_NICHE: u64 = u64::MAX - 1;
   let body = Body::given(ix, send.steps(), &[(ix.isa.sret(), 0)]);
   body.lines().find_map(|line| {
      let (value, place) = line.op().store().filter(|(_, place)| place.size == 8)?;
      let tag = line.number(value).filter(|&tag| tag >= FIRST_NICHE)?;
      (line.in_given(place) == Some(0)).then_some(tag)
   })
}

fn sink_send(ix: &CodeMap<'_>, table: usize) -> Option<usize> {
   const MOST_ALIGN: usize = 64;
   let layout = ix.vtable(table).filter(|_| table.is_multiple_of(8))?;
   if !(0x20..=0x2000).contains(&layout.size) || layout.align > MOST_ALIGN {
      return None;
   }
   let is_function = |slot: usize| {
      let func = ix.image.one_word_from(table + slot * 8);
      func.is_some_and(|func| ix.image.is_function(func))
   };
   let whole = [0, 3, 4, 5, 6].into_iter().all(is_function);
   whole.then(|| ix.image.one_word_from(table + START_SEND))?
}
