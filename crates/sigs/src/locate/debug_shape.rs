use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      Value,
      flow::Val,
   },
};

const ENTRY: isize = 16;
const LETTERS_AT_MOST: usize = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
   pub disp:   usize,
   pub vtable: usize,
}

#[derive(Clone, Debug)]
pub struct Layout {
   pub fmt:    usize,
   pub names:  Vec<String>,
   pub fields: Vec<Field>,
}

impl Layout {
   pub fn field(&self, name: &[u8]) -> Found<Field> {
      self
         .names
         .iter()
         .position(|known| known.as_bytes() == name)
         .map(|at| self.fields[at])
         .ok_or_else(|| {
            format!(
               "the Debug layout has no field {}",
               String::from_utf8_lossy(name)
            )
         })
   }

   pub fn offset(&self, name: &[u8]) -> Found<usize> {
      self.field(name).map(|field| field.disp)
   }

   fn is_shaped_alike(&self, other: &Self) -> bool {
      self.names == other.names
         && self
            .fields
            .iter()
            .zip(&other.fields)
            .all(|(ours, theirs)| ours.disp == theirs.disp)
   }
}

pub fn layout(ix: &CodeMap<'_>, name: &[u8]) -> Found<Layout> {
   let mut prefix = name.to_vec();
   prefix.push(b' ');
   let mut found = Vec::<Layout>::new();
   for hit in ix.text(&prefix) {
      for func in ix.loaders(hit..hit + 1).iter() {
         if let Some(layout) = read(ix, func, hit, name)
            && !found.iter().any(|known| known.is_shaped_alike(&layout))
         {
            found.push(layout);
         }
      }
   }
   match found.len() {
      1 => Ok(found.remove(0)),
      count => {
         Err(format!(
            "{count} {} Debug layouts",
            String::from_utf8_lossy(name)
         ))
      },
   }
}

pub fn field_names<'a>(text: &'a [u8], name: &[u8]) -> Option<Vec<&'a str>> {
   let text = str::from_utf8(text).ok()?;
   let mut words = text.split(' ');
   if words.next()?.as_bytes() != name {
      return None;
   }
   let names = words.collect::<Vec<&str>>();
   let valid = |word: &&str| {
      !word.is_empty()
         && word
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
   };
   (!names.is_empty() && names.iter().all(valid)).then_some(names)
}

fn read(ix: &CodeMap<'_>, func: &Func<'_>, hit: usize, name: &[u8]) -> Option<Layout> {
   let [Some(this), Some(text_reg), Some(len_reg), Some(values_reg)] =
      [0, 1, 2, 3].map(|index| ix.isa.arg(index))
   else {
      return None;
   };
   let mut steps = func.steps();
   if let Some(first) = steps.iter_mut().find(|step| step.writes & 1 << this != 0)
      && first.op
         == (Op::Load {
            reg:  this,
            base: this,
            disp: 0,
            size: 8,
         })
   {
      first.op = Op::Offset {
         reg:  this,
         base: this,
         disp: 0,
      };
   }
   let body = Body::given(ix, steps, &[(this, 0)]);
   let mut memory = HashMap::<isize, Val>::new();
   for (step, before) in body.steps.iter().zip(&body.regs) {
      match step.op {
         Op::Store {
            value,
            base,
            disp,
            size: 8,
         } => {
            if let Val::Stack(slot) = before[usize::from(base)] {
               let stored = match value {
                  Value::Reg(reg) => before[usize::from(reg)],
                  Value::Imm(imm) => Val::Imm(imm),
               };
               memory.insert(slot + disp, stored);
            }
         },
         Op::Call(_) if before[usize::from(text_reg)] == Val::Addr(hit) => {
            let Val::Imm(len) = before[usize::from(len_reg)] else {
               return None;
            };
            let len = usize::try_from(len)
               .ok()
               .filter(|&len| len <= LETTERS_AT_MOST)?;
            let names = field_names(ix.image.read(hit, len)?, name)?;
            let Val::Stack(array) = before[usize::from(values_reg)] else {
               return None;
            };
            let fields = (0..names.len())
               .map(|at| {
                  let entry = array + ENTRY * isize::try_from(at).ok()?;
                  let pointer = *memory.get(&entry)?;
                  let through = || memory.get(&pointer.stack()?)?.given();
                  let disp = pointer.given().or_else(through)?;
                  let Val::Addr(vtable) = *memory.get(&(entry + 8))? else {
                     return None;
                  };
                  Some(Field {
                     disp: usize::try_from(disp).ok()?,
                     vtable,
                  })
               })
               .collect::<Option<Vec<Field>>>()?;
            return Some(Layout {
               fmt: func.start,
               names: names.into_iter().map(str::to_owned).collect(),
               fields,
            });
         },
         _ => {},
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use super::field_names;

   #[test]
   fn compact_debug_text_lists_the_fields() {
      assert_eq!(
         field_names(
            b"GifFavorite url src width height video gif_src",
            b"GifFavorite"
         ),
         Some(vec!["url", "src", "width", "height", "video", "gif_src"])
      );
      assert_eq!(field_names(b"GifFavorite", b"GifFavorite"), None);
      assert_eq!(field_names(b"MediaItem url", b"GifFavorite"), None);
      assert_eq!(field_names(b"GifFavorite url  src", b"GifFavorite"), None);
      assert_eq!(field_names(b"GifFavorite url Src", b"GifFavorite"), None);
   }
}
