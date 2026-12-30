use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow,
   },
   pick::Pick,
};

#[derive(Clone, Copy)]
struct Takes {
   object:    Reg,
   key:       Reg,
   key_bytes: Reg,
   value:     Reg,
}

impl Takes {
   fn of(isa: Isa) -> Found<Self> {
      Ok(Self {
         object:    isa.takes_after_slot(0)?,
         key:       isa.takes(1)?,
         key_bytes: isa.takes(2)?,
         value:     isa.takes(3)?,
      })
   }

   fn key_at(self, before_call: &[Step]) -> Option<(usize, usize)> {
      let latest = || before_call.iter().rev().map(|step| step.op);
      let mut addresses = latest().filter_map(Op::address);
      let (_, text) = addresses.find(|&(reg, _)| reg == self.key)?;
      let mut len = self.key_bytes;
      for op in latest() {
         match op {
            Op::Imm { reg, value } if reg == len => {
               return Some((text, usize::try_from(value).ok()?));
            },
            Op::Move { dst, src } if dst == len => len = src,
            _ => {},
         }
      }
      None
   }
}

struct Entry<'ix> {
   key:    &'ix [u8],
   at:     usize,
   writer: usize,
}

pub struct Written<'ix> {
   pub func: Func<'ix>,
   takes:    Takes,
   body:     Body,
   entries:  Vec<Entry<'ix>>,
}

impl<'ix> Written<'ix> {
   fn new(ix: &'ix CodeMap<'ix>, func: Func<'ix>, steps: Vec<Step>) -> Found<Self> {
      let takes = Takes::of(ix.isa)?;
      let calls = steps.iter().enumerate();
      let calls = calls.filter_map(|(at, step)| Some((at, step.op.callee()?)));
      let mut from = 0;
      let entries = calls.filter_map(|(at, writer)| {
         let before = &steps[std::mem::replace(&mut from, at + 1)..at];
         let (text, len) = takes.key_at(before)?;
         let key = ix.image.read(text, len)?;
         Some(Entry { key, at, writer })
      });
      Ok(Self {
         func,
         takes,
         entries: entries.collect(),
         body: Body::given(ix, steps, &[(takes.object, 0)]),
      })
   }

   fn entry(&self, key: &[u8]) -> Found<&Entry<'ix>> {
      let mut entries = self.entries.iter();
      entries
         .find(|entry| entry.key == key)
         .ok_or_else(|| format!("nothing serializes {}", String::from_utf8_lossy(key)))
   }

   pub fn writer(&self, key: &[u8]) -> Found<usize> {
      Ok(self.entry(key)?.writer)
   }

   pub fn offset(&self, key: &[u8]) -> Found<usize> {
      let at = self.entry(key)?.at;
      let value = self.body.regs[at][usize::from(self.takes.value)];
      let value = self.body.resolved(at, value).given();
      let disp = value.and_then(|disp| usize::try_from(disp).ok());
      disp.ok_or_else(|| {
         format!(
            "{} is missing after serializing",
            String::from_utf8_lossy(key)
         )
      })
   }

   fn has(&self, keys: &[&[u8]]) -> bool {
      keys.iter().all(|key| self.offset(key).is_ok())
   }
}

fn single<'ix>(found: Vec<Written<'ix>>, name: &[u8]) -> Found<Written<'ix>> {
   let name = String::from_utf8_lossy(name);
   found.into_iter().single(&format!("{name} serializer"))
}

pub fn written_with<'ix>(ix: &'ix CodeMap<'ix>, key: &[u8]) -> Found<Written<'ix>> {
   let what = format!("function that writes {}", String::from_utf8_lossy(key));
   let func = ix.text_users(key).one(&what)?;
   Written::new(ix, func, func.steps())
}

pub fn serializers<'ix>(
   ix: &'ix CodeMap<'ix>,
   name: &[u8],
   keys: &[&[u8]],
) -> Found<Vec<Written<'ix>>> {
   let users = ix.text_users(name).into_iter();
   let mut found = users
      .map(|func| Written::new(ix, func, func.steps()))
      .collect::<Found<Vec<_>>>()?;
   found.retain(|written| written.entry(name).is_ok() && written.has(keys));
   Ok(found)
}

pub fn serializer<'ix>(ix: &'ix CodeMap<'ix>, name: &[u8], keys: &[&[u8]]) -> Found<Written<'ix>> {
   single(serializers(ix, name, keys)?, name)
}

pub fn writes_struct<'ix>(
   ix: &'ix CodeMap<'ix>,
   name: &[u8],
   keys: &[&[u8]],
) -> Found<Written<'ix>> {
   let texts = ix.text(name).into_iter();
   let users = texts.flat_map(|text| ix.plain_loaders(text..text + 1));
   let users = ix.funcs(users.map(|func| func.start)).into_iter();
   let mut found = users
      .map(|func| Written::new(ix, func, func.plain_steps()))
      .collect::<Found<Vec<_>>>()?;
   found.retain(|written| written.has(keys));
   single(found, name)
}

pub fn writes_string(ix: &CodeMap<'_>, func: usize) -> Found<bool> {
   const PTR: isize = 8;
   const LEN: isize = 16;
   let takes = Takes::of(ix.isa)?;
   let steps = ix
      .function(func)
      .ok_or("no function serializes a String")?
      .steps();
   let loads = |step: &Step, wanted: Reg, disp: isize| {
      let (reg, place) = step.op.load()?;
      (reg == wanted && place.disp == disp && place.size == 8).then_some(place.base)
   };
   Ok(steps.windows(2).any(|pair| {
      let ptr = loads(&pair[0], takes.key, PTR);
      ptr.is_some() && ptr == loads(&pair[1], takes.key_bytes, LEN)
   }))
}

pub fn variant(ix: &CodeMap<'_>, func: Func<'_>, name: &[u8]) -> Found<u64> {
   let variant = Variant {
      ix,
      name,
      index: Takes::of(ix.isa)?.value,
      steps: func.steps(),
   };
   let what = format!("discriminant of variant {}", String::from_utf8_lossy(name));
   match (ix.isa, ix.isa.arg(4), ix.isa.arg(5)) {
      (Isa::X86_64 { .. }, Some(text), Some(len)) => variant.followed(text, len).agreed(&what),
      (_, text, len) => {
         variant
            .before_call(text, len)
            .ok_or_else(|| format!("no {what}"))
      },
   }
}

struct Variant<'v> {
   ix:    &'v CodeMap<'v>,
   name:  &'v [u8],
   index: Reg,
   steps: Vec<Step>,
}

impl Variant<'_> {
   fn is_named(&self, at: usize) -> bool {
      self.ix.image.read(at, self.name.len()) == Some(self.name)
   }

   fn followed(&self, text: Reg, len: Reg) -> impl Iterator<Item = u64> {
      let steps = self.steps.iter().enumerate();
      steps.filter_map(move |(at, step)| {
         let (reg, target) = step.op.address()?;
         let known = (reg == text && self.is_named(target)).then(|| self.known_at_call(at))??;
         let len = known[usize::from(len)].and_then(|len| usize::try_from(len).ok());
         known[usize::from(self.index)].filter(|_| len == Some(self.name.len()))
      })
   }

   fn known_at_call(&self, mut at: usize) -> Option<[Option<u64>; 32]> {
      const REACH: usize = 64;
      let mut known = [None; 32];
      for _ in 0..REACH {
         let step = self.steps.get(at)?;
         match step.op {
            _ if flow::calls(step) => return Some(known),
            Op::Jump(target) => {
               at = self.steps.iter().position(|step| step.at == target)?;
               continue;
            },
            Op::Fork(_) | Op::Ret => return None,
            _ => {},
         }
         for (reg, value) in (0..).zip(&mut known) {
            *value = value.filter(|_| !step.sets(reg));
         }
         if let Some((reg, value)) = step.op.constant() {
            known[usize::from(reg)] = Some(value);
         }
         at += 1;
      }
      None
   }

   fn before_call(&self, text: Option<Reg>, len: Option<Reg>) -> Option<u64> {
      let (mut block, mut since_call) = (0, 0);
      for (at, step) in self.steps.iter().enumerate() {
         let called = step.op.callee().is_some();
         if step.op.goes_to().is_none() {
            continue;
         }
         let index = |from: usize| {
            let constants = self.steps[from..at]
               .iter()
               .filter_map(|step| step.op.constant());
            let mut constants = constants.rev().filter(|&(reg, _)| reg == self.index);
            constants.next().map(|(_, value)| value)
         };
         if !self.names(&self.steps[block..at], text, len) {
            block = at + 1;
            since_call = if called { at + 1 } else { since_call };
         } else if let Some(index) = index(block) {
            return Some(index);
         } else if called {
            return index(since_call);
         }
      }
      None
   }

   fn names(&self, block: &[Step], text: Option<Reg>, len: Option<Reg>) -> bool {
      let sp = self.ix.isa.sp();
      let mut lens = block.iter().filter_map(|step| {
         match (len, step.op) {
            (Some(len), Op::Imm { reg, value }) if reg == len => Some(value),
            (
               None,
               Op::Store {
                  value: Value::Imm(value),
                  base,
                  ..
               },
            ) if base == sp => Some(value),
            _ => None,
         }
      });
      let mut texts = block.iter().filter_map(|step| step.op.address());
      lens.any(|len| usize::try_from(len) == Ok(self.name.len()))
         && texts.any(|(reg, at)| text.is_none_or(|text| text == reg) && self.is_named(at))
   }
}
