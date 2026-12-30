use std::collections::HashMap;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      flow::{
         self,
         Val,
      },
   },
   pick::Pick,
};

const KEYS: [&[u8]; 7] = [
   b"name",
   b"type",
   b"priority",
   b"payload_type",
   b"rtx_payload_type",
   b"encode",
   b"decode",
];
const SIZE_LIMIT: usize = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodecWriter {
   pub size:     usize,
   pub encode:   usize,
   pub priority: usize,
   pub kind:     usize,
   pub name:     usize,
   pub write:    usize,
}

pub fn codec_writer(ix: &CodeMap<'_>) -> Found<CodecWriter> {
   let named = |key: &[u8]| ix.literal(key);
   let writers = named(b"priority").and(&named(b"payload_type"));
   let writers = writers.and(&named(b"rtx_payload_type"));
   let layouts = writers.iter().filter_map(|func| layout(ix, func));
   layouts.single("voice codec writer")
}

fn layout(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<CodecWriter> {
   let fields = fields(ix, func);
   let at = |key: &[u8]| {
      let mut offsets = fields
         .iter()
         .filter(|(known, _)| *known == key)
         .map(|&(_, at)| at);
      let first = offsets.next()?;
      offsets.all(|other| other == first).then_some(first)
   };
   let offsets = KEYS.map(at);
   let last = offsets
      .iter()
      .copied()
      .collect::<Option<Vec<_>>>()?
      .into_iter()
      .max()?;
   let [name, kind, priority, _, _, encode, _] = offsets;
   let size = (last + size_of::<u32>()).next_multiple_of(size_of::<usize>());
   (size <= SIZE_LIMIT && priority? % align_of::<u32>() == 0).then_some(CodecWriter {
      write: func.start,
      name: name?,
      kind: kind?,
      priority: priority?,
      encode: encode?,
      size,
   })
}

fn fields(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<(&'static [u8], usize)> {
   let taken = usize::from(!matches!(ix.isa, Isa::Aarch64));
   let (Some(codec), Some(text), Some(len), Some(value)) = (
      ix.isa.arg(taken),
      ix.isa.arg(1),
      ix.isa.arg(2),
      ix.isa.arg(3),
   ) else {
      return Vec::new();
   };
   let mut inside = [None::<isize>; 32];
   inside[usize::from(codec)] = Some(0);
   let mut joins = HashMap::<usize, [Option<isize>; 32]>::new();
   let mut returned = false;
   let mut found = Vec::new();
   flow::walk(ix.isa, &func.steps(), |_, step, regs| {
      if let Some(joined) = joins.remove(&step.at) {
         if returned {
            inside = joined;
         } else {
            for (mine, theirs) in inside.iter_mut().zip(joined) {
               *mine = mine.filter(|_| *mine == theirs);
            }
         }
      }
      returned = matches!(step.op, Op::Ret | Op::Jump(_));
      if flow::calls(step) {
         let key = match (regs[usize::from(text)], regs[usize::from(len)]) {
            (Val::Addr(at), Val::Imm(len)) => {
               KEYS
                  .into_iter()
                  .find(|key| key.len() as u64 == len && ix.image.read(at, key.len()) == Some(*key))
            },
            _ => None,
         };
         let disp = inside[usize::from(value)].and_then(|at| usize::try_from(at).ok());
         if let (Some(key), Some(disp)) = (key, disp) {
            found.push((key, disp));
         }
      }
      let before = inside;
      for (reg, at) in inside.iter_mut().enumerate() {
         let saved_by_caller = flow::calls(step) && ix.isa.caller_saved() & 1 << reg != 0;
         if step.writes & 1 << reg != 0 || saved_by_caller {
            *at = None;
         }
      }
      match step.op {
         Op::Move { dst, src } => inside[usize::from(dst)] = before[usize::from(src)],
         Op::Offset { reg, base, disp } => {
            inside[usize::from(reg)] = before[usize::from(base)].map(|at| at + disp);
         },
         Op::Fork(target) | Op::Jump(target) => {
            joins.insert(target, inside);
         },
         _ => {},
      }
   });
   found
}
