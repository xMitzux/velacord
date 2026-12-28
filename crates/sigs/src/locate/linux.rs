use crate::{
   Found,
   index::{
      Body,
      Index,
      Isa,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
   },
   pick::Pick,
};

const WORD: u8 = 8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct LinuxPrimaryDisplay {
   pub primary_display: usize,
   pub displays:        usize,
}

pub fn linux_primary_display(ix: &Index<'_>) -> Found<LinuxPrimaryDisplay> {
   const HEAD: usize = 16;
   let (this, slot) = (ix.isa.takes(0)?, ix.isa.returns_through()?);
   let behind_slot = ix.isa.takes_after_slot(0)?;
   let client_of = |head: &[Step]| {
      let keeps_slot = head
         .iter()
         .any(|step| matches!(step.op, Op::Move { src, .. } if src == slot));
      if slot != this && keeps_slot {
         return None;
      }
      borrows(head, this).find_map(|borrow| borrow.matches_client(head, this))
   };
   let methods = ix.heads(HEAD, |head| client_of(head).is_some());
   let found = methods.iter().filter_map(|method| {
      let client = client_of(&method.head(HEAD))?;
      let displays = method_before(ix, method.start)?;
      let func = ix.func(displays).ok()?;
      let same_client = borrows(&func.head(HEAD), behind_slot).any(|borrow| borrow.cell == client);
      (same_client && returns_nothing(ix.isa, &func.steps(), slot)).then_some(LinuxPrimaryDisplay {
         primary_display: method.start,
         displays,
      })
   });
   found.single("the primary display of Linux")
}

fn method_before(ix: &Index<'_>, method: usize) -> Option<usize> {
   const SLOT: usize = 8;
   let slots = ix.image.pointers_to(method).into_iter();
   let methods = slots.filter_map(|slot| {
      ix.code_at(slot + SLOT)?;
      ix.code_at(slot.checked_sub(SLOT)?)
   });
   methods.lone()
}

struct Borrow {
   at:    usize,
   count: Reg,
   cell:  isize,
}

fn borrows(head: &[Step], this: Reg) -> impl Iterator<Item = Borrow> {
   const NEAR: usize = 2;
   const FULL: u64 = i64::MAX.cast_unsigned();
   head.iter().enumerate().filter_map(move |(at, step)| {
      let (count, from) = step.op.loads_word()?;
      let near = &head[at.saturating_sub(NEAR)..head.len().min(at + NEAR + 1)];
      let mut numbers = near.iter().filter_map(|step| step.op.constant());
      let checks = numbers.any(|(_, number)| number == FULL);
      (from.base == this && checks).then_some(Borrow {
         at,
         count,
         cell: from.offset,
      })
   })
}

impl Borrow {
   fn matches_client(&self, head: &[Step], this: Reg) -> Option<isize> {
      const WAYLAND: u64 = 2;
      let kind = self.cell.checked_add(isize::from(WORD))?;
      let rest = &head[self.at + 1..];
      let counts = rest
         .iter()
         .any(|step| matches!(step.op, Op::Offset { base, offset: 1, .. } if base == self.count));
      let keeps = rest.iter().any(
         |step| matches!(step.op.store(), Some((_, into)) if into == Place::word(this, self.cell)),
      );
      let compares = rest.iter().any(|step| {
         let compared = step.op.compares();
         compared.is_some_and(|(place, value)| {
            (place.base, place.offset, value) == (this, kind, WAYLAND)
         })
      });
      let tests = || {
         let mut loads = rest.iter().enumerate();
         let (at, reg) = loads.find_map(|(at, step)| {
            let (reg, from) = step.op.load()?;
            (from == Place::word(this, kind)).then_some((at, reg))
         })?;
         let test = Op::Cmp {
            reg,
            value: WAYLAND,
         };
         Some(rest[at + 1..].iter().any(|step| step.op == test))
      };
      (counts && keeps && (compares || tests() == Some(true))).then_some(self.cell)
   }
}

fn returns_nothing(isa: Isa, steps: &[Step], slot: Reg) -> bool {
   const EMPTY: [u64; 3] = [0, 8, 0];
   const PIECE: usize = EMPTY.len();
   let mut slots = RegSet::of(slot);
   for step in steps {
      if let Op::Move { dst, src } = step.op
         && slots.has(src)
      {
         slots.add(dst);
      }
   }
   steps.windows(PIECE).any(|piece| {
      let number = |value: Value| {
         match value {
            Value::Imm(number) => Some(number),
            _ if isa.is_zero(value) => Some(0),
            Value::Reg(held) => {
               let mut numbers = piece.iter().filter_map(|step| step.op.constant());
               numbers.find_map(|(reg, number)| (reg == held).then_some(number))
            },
         }
      };
      let stores = piece.iter().flat_map(|step| step.op.stores());
      let stores = stores.filter(|(_, into)| slots.has(into.base) && into.size == WORD);
      let stores = stores.map(|(value, into)| (into.offset, number(value)));
      let stores = stores.collect::<Vec<_>>();
      (0..)
         .step_by(usize::from(WORD))
         .zip(EMPTY)
         .all(|(at, number)| stores.contains(&(at, Some(number))))
   })
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct WaylandFrame {
   pub frame:        usize,
   pub force_render: usize,
   pub ping:         usize,
}

const STATUS: isize = 0x10;

pub fn wayland_frame(ix: &Index<'_>) -> Found<WaylandFrame> {
   const HEAD: usize = 80;
   let this = ix.isa.takes(0)?;
   let source = ix.source("linux/wayland/window.rs");
   let frames = source.into_iter().filter_map(|func| {
      let head = func.head(HEAD);
      let mut loads = head.iter().filter_map(|step| step.op.loads_word());
      loads.find(|&(_, from)| from == Place::word(this, 0))?;
      let body = Body::given(ix, head, &[(this, 0)]);
      let loads = |offset: isize| {
         body.lines().any(|line| {
            let load = line.op().loads_word();
            load.is_some_and(|(_, from)| line.in_given(from) == Some(offset))
         })
      };
      let marked = marks_in_flight(&body)?;
      (loads(0) && loads(isize::from(WORD))).then_some((func, body, marked))
   });
   let (func, body, marked) = frames.single("the frame of a Wayland window")?;
   let flags = body.lines().skip(marked).filter_map(|line| {
      let (_, from) = line.op().load().filter(|(_, from)| from.size == 1)?;
      match line.reg(from.base).read_from_given() {
         Some((0, bias)) => Some(bias + from.offset),
         _ => None,
      }
   });
   let force_render = flags.map(usize::try_from).next();
   let Some(Ok(force_render)) = force_render else {
      return Err(format!("{func:?} reads no flag that forces a frame"));
   };
   Ok(WaylandFrame {
      frame: func.start,
      force_render,
      ping: ping(ix, this)?,
   })
}

fn marks_in_flight(body: &Body) -> Option<usize> {
   let holds_one = |value: Value| {
      match value {
         Value::Imm(number) => number == 1,
         Value::Reg(reg) => {
            body
               .steps
               .iter()
               .any(|step| step.op.constant() == Some((reg, 1)))
         },
      }
   };
   body.lines().find_map(|line| {
      let (status, from) = line.op().loads_word()?;
      if line.in_given(from) != Some(STATUS) {
         return None;
      }
      let next = body
         .after(line.at)
         .take_while(|line| !line.step.sets(status));
      let mut marks = next.filter(|line| {
         let store = line.op().store();
         store.is_some_and(|(value, into)| into == Place::byte(status, STATUS) && holds_one(value))
      });
      marks.next().map(|line| line.at)
   })
}

fn ping(ix: &Index<'_>, this: Reg) -> Found<usize> {
   const HEAD: usize = 8;
   const LARGEST: usize = 0x80;
   const LAST: u64 = 7;
   const REQUESTED: u64 = 5;
   const SURFACE: isize = 0x18;
   let tests_status = |head: &[Step]| {
      let mut loads = head.iter().filter_map(|step| step.op.loads_word());
      let status = loads.find(|&(_, from)| from == Place::word(this, STATUS));
      let reads = |status: Reg| {
         let byte = Place::byte(status, STATUS);
         head
            .iter()
            .any(|step| step.op.load().is_some_and(|(_, from)| from == byte))
      };
      status.is_some_and(|(status, _)| reads(status))
         && head
            .iter()
            .any(|step| matches!(step.op, Op::Cmp { value: LAST, .. }))
   };
   let requests = ix.heads(HEAD, tests_status);
   let requests = requests.iter().filter(|func| func.size() <= LARGEST);
   let pings = requests.filter_map(|func| {
      let requested = func.has(|op| {
         let stores = |(value, into): (Value, Place)| {
            value == Value::Imm(REQUESTED) && (into.offset, into.size) == (STATUS, 1)
         };
         matches!(op, Op::Imm {
            value: REQUESTED,
            ..
         }) || op.store().is_some_and(stores)
      });
      let body = Body::given(ix, func.steps(), &[(this, 0)]);
      let last = body.lines().last()?;
      let Op::Jump(ping) = last.op() else {
         return None;
      };
      let passes = last.reg(this).given() == Some(SURFACE);
      (requested && passes && ix.image.is_code(ping)).then_some(ping)
   });
   pings.single("the request for a Wayland frame")
}
