use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Place,
      Reg,
      Step,
      Value,
   },
   locate::parts::{
      Boxed,
      Tag,
   },
   pick::Pick,
};

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct SubmenuLayout {
   pub tag:   u64,
   pub open:  usize,
   pub mode:  Tag<u64>,
   pub entry: Boxed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
   Number(u64),
   Address,
   Other,
}

struct Written {
   at:    usize,
   place: Place,
   word:  Word,
}

impl Written {
   const fn small(&self) -> Option<u64> {
      match self.word {
         Word::Number(number) if number < 0x10 => Some(number),
         _ => None,
      }
   }
}

pub fn submenu(ix: &Index<'_>) -> Found<SubmenuLayout> {
   const HEAD: usize = 40;
   const STUB: usize = 4;
   let sp = ix.isa.sp();
   let len = ix.isa.takes(2)?;
   let copied = |target: usize| {
      let stub = ix.outlined(target, STUB)?;
      let mut numbers = stub.iter().filter_map(|step| step.op.constant());
      numbers.find_map(|(reg, value)| (reg == len).then_some(value))
   };
   let shaped = ix.heads(HEAD, |head| shape(head, sp, |_| Some(0)).is_some());
   let found = shaped.iter().filter_map(|func| {
      let layout = shape(&func.head(HEAD), sp, copied)?;
      Some((func.start, layout))
   });
   let found = found.collect::<Vec<_>>();
   let layouts = found.iter().map(|&(_, layout)| layout).settled();
   if let [layout] = layouts[..] {
      return Ok(layout);
   }
   let menus = ix.text(b"DESKTOP_ADD_TO_FRIEND_GROUP").into_iter();
   let menus = menus.flat_map(|key| ix.flat_loaders(key..key + 1).starts());
   let menus = ix.funcs(menus);
   let known = menus.iter().flat_map(Func::calls).collect::<Vec<_>>();
   let named = found.iter().filter(|(func, _)| known.contains(func));
   named
      .map(|&(_, layout)| layout)
      .agreed("MenuItem::submenu constructor")
      .map_err(|err| format!("{err}, among {layouts:x?}"))
}

fn written(head: &[Step]) -> Vec<Written> {
   let mut regs = [Word::Other; 32];
   let mut written = Vec::new();
   for (at, step) in head.iter().enumerate() {
      let words = step.op.stores().filter(|(_, place)| place.size == 8);
      written.extend(words.map(|(value, place)| {
         let word = match value {
            Value::Imm(number) => Word::Number(number),
            Value::Reg(reg) => regs[usize::from(reg)],
         };
         Written { at, place, word }
      }));
      for (reg, word) in regs.iter_mut().enumerate() {
         if step.writes & 1 << reg != 0 {
            *word = Word::Other;
         }
      }
      match step.op {
         Op::Imm { reg, value } => regs[usize::from(reg)] = Word::Number(value),
         Op::Addr { reg, .. } => regs[usize::from(reg)] = Word::Address,
         _ => {},
      }
   }
   written
}

fn shape(head: &[Step], sp: Reg, copied: impl Fn(usize) -> Option<u64>) -> Option<SubmenuLayout> {
   let mut written = written(head);
   let mut starts = written
      .iter()
      .filter(|write| write.place.offset == 0 && write.place.base != sp);
   let (tagged, item, tag) =
      starts.find_map(|write| Some((write.at, write.place.base, write.small()?)))?;
   written.retain(|write| write.place.base == item);
   let holds = |offset: isize, word: Word| {
      let mut at = written.iter().filter(|write| write.place.offset == offset);
      at.next().is_some_and(|write| write.word == word)
   };
   let builder = written
      .iter()
      .map(|write| write.place.offset)
      .find(|&at| at > 0 && holds(at, Word::Other) && holds(at + 8, Word::Address))?;
   let mut kinds = written
      .iter()
      .filter(|write| write.place.offset > builder + 8);
   let (kind, kind_value) = kinds.find_map(|write| Some((write.place.offset, write.small()?)))?;
   let mut before = head[..tagged].iter();
   let props = before.find_map(|step| {
      match step.op {
         Op::Offset { base, offset, .. } if base == item && offset > kind => Some(offset),
         _ => None,
      }
   })?;
   let props_size = before.find_map(|step| {
      let number = step.op.constant().map(|(_, value)| Some(value));
      number.or_else(|| step.op.goes_to().map(&copied))
   })??;
   Some(SubmenuLayout {
      tag,
      open: usize::try_from(builder).ok()?,
      mode: Tag {
         at:    usize::try_from(kind).ok()?,
         value: kind_value,
      },
      entry: Boxed {
         at:    usize::try_from(props).ok()?,
         bytes: usize::try_from(props_size).ok()?,
      },
   })
}
