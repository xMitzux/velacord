use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Op,
      Place,
      Step,
   },
   locate::entry_hookable,
   pick::Pick,
};

pub const WS_MESSAGE_TEXT_TAG: u64 = 2;
pub const ON_DISPATCH_SLOT: usize = 0x20;

const LIST_PTR: isize = 0x10;
const LIST_LEN: isize = 0x18;
const HEAD: usize = 24;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DispatchObservers {
   pub register: usize,
   pub lock:     isize,
}

pub fn dispatch_observers(ix: &Index<'_>) -> Found<DispatchObservers> {
   let locks = observer_locks(ix)?;
   let lock_of = |step: &Step| {
      let offset = match step.op {
         Op::Offset { offset, .. } | Op::Load { offset, .. } => offset,
         Op::Imm { value, .. } => isize::try_from(value).ok()?,
         _ => return None,
      };
      locks.contains(&offset).then_some(offset)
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
   let (register, lock) = found.into_iter().single("dispatch observer registration")?;
   entry_hookable(ix, register)?;
   Ok(DispatchObservers { register, lock })
}

fn observer_locks(ix: &Index<'_>) -> Found<Vec<isize>> {
   const PANIC: &[u8] = b"dispatch observer panicked";
   let texts = ix.text(PANIC).into_iter();
   let ends = |at: &usize| {
      ix.bytes(at + PANIC.len())
         .is_some_and(|[next]: [u8; 1]| next != b' ')
   };
   let text = texts
      .filter(ends)
      .single("dispatch observer panicked anchor")?;
   let fans = ix.funcs(ix.uses(text));
   let own = fans
      .iter()
      .flat_map(|func| list_locks(&func.steps()))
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
      Some(list_locks(&steps[..call]))
   });
   let before = before.flatten().settled();
   if !before.is_empty() {
      return Ok(before);
   }
   Ok(callers.iter().flat_map(|steps| list_locks(steps)).settled())
}

fn list_locks(steps: &[Step]) -> Vec<isize> {
   let mut named = Vec::new();
   let mut locks = Vec::new();
   for (step, next) in steps.iter().zip(steps.iter().skip(1)) {
      let loads = step.op.load().zip(next.op.load());
      if let Some(((data, ptr), (_, len))) = loads {
         let lock = ptr.offset - LIST_PTR;
         let list = ptr == Place::word(ptr.base, lock + LIST_PTR)
            && len == Place::word(ptr.base, lock + LIST_LEN);
         if list && lock > 0 && data != ptr.base && named.contains(&lock) {
            locks.push(lock);
         }
      }
      if let Op::Offset { offset, .. } | Op::Load { offset, .. } = step.op {
         named.push(offset);
      }
   }
   locks
}

fn behind_client(ix: &Index<'_>, func: &Func<'_>) -> Option<isize> {
   let body = Body::given(ix, func.steps(), &[(ix.isa.arg(0)?, 0)]);
   let (mut locks, mut stores) = (Vec::new(), Vec::new());
   for line in body.lines() {
      let (base, offset, list) = match (line.op(), line.op().store()) {
         (Op::Atomic { base, offset }, _) => (base, offset, &mut locks),
         (_, Some((_, place))) if place.size == 8 => (place.base, place.offset, &mut stores),
         _ => continue,
      };
      if let Some((0, field)) = line.reg(base).read_from_given() {
         list.push(field + offset);
      }
   }
   let lock = locks.into_iter().settled().into_iter().lone()?;
   (lock > 0 && stores.contains(&(lock + LIST_LEN)) && registers_many(ix, func)).then_some(lock)
}

fn registers_many(ix: &Index<'_>, register: &Func<'_>) -> bool {
   const REACH: usize = 16;
   const LEAST: usize = 10;
   let Some(table) = ix.isa.arg(2) else {
      return false;
   };
   let observers = register.flat_call_sites().into_iter().filter_map(|site| {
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

pub fn send(ix: &Index<'_>) -> Found<GatewaySend> {
   let (vtable, start_send_fn, ok_tag) = socket_sink(ix)?;
   let slots = ix.image.pointers_to(start_send_fn).into_iter();
   let shared = slots.filter(|slot| {
      let table = slot.checked_sub(START_SEND);
      table.and_then(|table| sink_send(ix, table)) == Some(start_send_fn)
   });
   Ok(GatewaySend {
      slots: shared.chain([vtable + START_SEND]).settled(),
      send:  start_send_fn,
      sent:  ok_tag,
   })
}

fn socket_sink(ix: &Index<'_>) -> Found<(usize, usize, u64)> {
   if ix.isa.word() != 8 {
      return Err("the gateway socket is only known on 64-bit builds".to_owned());
   }
   let texts = ix
      .text(b"gateway connect adopted the early socket")
      .into_iter();
   let opens = ix.funcs(ix.uses(texts.single("gateway adopt anchor")?));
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
      asserts.then(|| Some((vtable, send.start, ok_tag(ix, &send)?)))?
   });
   let mut sinks = sinks.collect::<Vec<_>>();
   sinks.dedup_by_key(|&mut (_, send, _)| send);
   sinks.into_iter().single("SocketSink vtable")
}

fn ok_tag(ix: &Index<'_>, send: &Func<'_>) -> Option<u64> {
   const FIRST_NICHE: u64 = u64::MAX - 1;
   let body = Body::given(ix, send.steps(), &[(ix.isa.sret(), 0)]);
   body.lines().find_map(|line| {
      let (value, place) = line.op().store().filter(|(_, place)| place.size == 8)?;
      let tag = line.number(value).filter(|&tag| tag >= FIRST_NICHE)?;
      (line.in_given(place) == Some(0)).then_some(tag)
   })
}

fn sink_send(ix: &Index<'_>, table: usize) -> Option<usize> {
   const MOST_ALIGN: usize = 64;
   let layout = ix.vtable(table).filter(|_| table.is_multiple_of(8))?;
   if !(0x20..=0x2000).contains(&layout.size) || layout.align > MOST_ALIGN {
      return None;
   }
   let is_function = |slot: usize| {
      let func = ix.image.read_usize(table + slot * 8);
      func.is_some_and(|func| ix.image.is_function(func))
   };
   let whole = [0, 3, 4, 5, 6].into_iter().all(is_function);
   whole.then(|| ix.image.read_usize(table + START_SEND))?
}
