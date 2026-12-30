use std::collections::HashMap;

use phoenix_hook::image::Image;

pub fn reflects(image: &Image<'_>, fields: &[(&[u8], u32)]) -> bool {
   const WRAPPER: [u8; 4] = 0x0B17_C0DE_u32.to_le_bytes();
   const LARGEST: usize = 1 << 20;
   let word = |at: usize| {
      image
         .read_u32(at)
         .and_then(|word| usize::try_from(word).ok())
   };
   let modules = image.search_data(&WRAPPER).into_iter().filter_map(|at| {
      let (disp, size) = (word(at + 8)?, word(at + 12)?);
      let bitcode = image.read(at + disp, Some(size).filter(|&size| size <= LARGEST)?)?;
      Module::read(bitcode.strip_prefix(b"BC\xC0\xDE")?)
   });
   modules.into_iter().any(|module| module.describes(fields))
}

enum Node {
   Text(Vec<u8>),
   Number(Option<i64>),
   List(Vec<u64>),
   Unread,
}

#[derive(Default)]
struct Module {
   shapes:    HashMap<u64, Vec<Shape>>,
   constants: Vec<Option<i64>>,
   nodes:     Vec<Node>,
}

mod block {
   pub const INFO: u64 = 0;
   pub const MODULE: u64 = 8;
   pub const CONSTANTS: u64 = 11;
   pub const METADATA: u64 = 15;
}

impl Module {
   fn read(bitcode: &[u8]) -> Option<Self> {
      const ENTER: u64 = 1;
      const TOP_WIDTH: u32 = 2;
      let mut bits = Bits {
         bytes: bitcode,
         at:    0,
      };
      let mut module = Self::default();
      while bits.at + 32 <= bitcode.len() * 8 {
         if bits.take(TOP_WIDTH)? != ENTER {
            return None;
         }
         module.enter(&mut bits)?;
      }
      Some(module)
   }

   fn enter(&mut self, bits: &mut Bits<'_>) -> Option<()> {
      let Header { id, width, end } = bits.header()?;
      if ![
         block::INFO,
         block::MODULE,
         block::CONSTANTS,
         block::METADATA,
      ]
      .contains(&id)
      {
         bits.at = end;
         return Some(());
      }
      let mut shapes = self.shapes.get(&id).cloned().unwrap_or_default();
      let mut described = None;
      loop {
         let record = match bits.take(width)? {
            0 => {
               bits.align();
               return Some(());
            },
            1 => {
               self.enter(bits)?;
               continue;
            },
            2 => {
               let shape = Shape::read(bits)?;
               let known = described.filter(|_| id == block::INFO);
               known
                  .map_or(&mut shapes, |id| self.shapes.entry(id).or_default())
                  .push(shape);
               continue;
            },
            3 => Record::plain(bits)?,
            kind => {
               shapes
                  .get(usize::try_from(kind - 4).ok()?)?
                  .read_record(bits)?
            },
         };
         match id {
            block::INFO if record.code == 1 => described = record.words.first().copied(),
            block::MODULE => self.global(&record),
            block::CONSTANTS => self.constant(&record),
            block::METADATA => self.metadata(record)?,
            _ => {},
         }
      }
   }

   fn global(&mut self, record: &Record<'_>) {
      let takes_value_id = matches!(record.code, 7..=9 | 14 | 15);
      self.constants.extend(takes_value_id.then_some(None));
   }

   fn constant(&mut self, record: &Record<'_>) {
      const SET_TYPE: u64 = 1;
      const NULL: u64 = 2;
      const INTEGER: u64 = 4;
      let number = match (record.code, record.words.first()) {
         (SET_TYPE, _) => return,
         (NULL, _) => Some(0),
         (INTEGER, Some(raw)) => {
            let size = (raw >> 1).cast_signed();
            Some(if raw & 1 == 1 { -size } else { size })
         },
         _ => None,
      };
      self.constants.push(number);
   }

   fn metadata(&mut self, record: Record<'_>) -> Option<()> {
      let node = match record.code {
         1 => {
            let bytes = record.words.iter().map(|&byte| u8::try_from(byte).ok());
            Node::Text(bytes.collect::<Option<_>>()?)
         },
         2 => {
            let constant = record.words.get(1).and_then(|&id| usize::try_from(id).ok());
            Node::Number(constant.and_then(|id| *self.constants.get(id)?))
         },
         3 | 5 => Node::List(record.words),
         35 => return self.strings(&record),
         4 | 6 | 10 | 11 | 36 | 38 | 39 => return Some(()),
         _ => Node::Unread,
      };
      self.nodes.push(node);
      Some(())
   }

   fn strings(&mut self, record: &Record<'_>) -> Option<()> {
      let (&[count, texts, ..], Some(blob)) = (&record.words[..], record.blob) else {
         return None;
      };
      let mut lengths = Bits {
         bytes: blob,
         at:    0,
      };
      let mut rest = blob.get(usize::try_from(texts).ok()?..)?;
      for _ in 0..count {
         let (text, after) = rest.split_at_checked(usize::try_from(lengths.varying(6)?).ok()?)?;
         self.nodes.push(Node::Text(text.to_vec()));
         rest = after;
      }
      Some(())
   }

   fn describes(&self, fields: &[(&[u8], u32)]) -> bool {
      let node = |id: &u64| self.nodes.get(usize::try_from(id.checked_sub(1)?).ok()?);
      self.nodes.iter().any(|list| {
         let Node::List(ids) = list else {
            return false;
         };
         let members = ids.windows(5).filter_map(|ids| {
            let [disp, size, count, kind, name] = ids else {
               return None;
            };
            let Node::Number(Some(disp)) = node(disp)? else {
               return None;
            };
            match (node(size)?, node(count)?, node(kind)?, node(name)?) {
               (Node::Number(_), Node::Number(_), Node::Text(_), Node::Text(name)) => {
                  Some((&name[..], u32::try_from(*disp).ok()?))
               },
               _ => None,
            }
         });
         members.eq(fields.iter().copied())
      })
   }
}

struct Record<'a> {
   code:  u64,
   words: Vec<u64>,
   blob:  Option<&'a [u8]>,
}

impl Record<'_> {
   fn plain(bits: &mut Bits<'_>) -> Option<Self> {
      const WIDTH: u32 = 6;
      let (code, count) = (bits.varying(WIDTH)?, bits.varying(WIDTH)?);
      let words = (0..count).map(|_| bits.varying(WIDTH));
      Some(Self {
         code,
         words: words.collect::<Option<_>>()?,
         blob: None,
      })
   }
}

#[derive(Clone, Copy)]
enum Part {
   Constant(u64),
   Exact(u32),
   Varying(u32),
   List,
   Blob,
}

#[derive(Clone)]
struct Shape(Vec<Part>);

impl Shape {
   fn read(bits: &mut Bits<'_>) -> Option<Self> {
      const LETTER: u32 = 6;
      let count = bits.varying(5)?;
      let parts = (0..count).map(|_| {
         if bits.take(1)? == 1 {
            return Some(Part::Constant(bits.varying(8)?));
         }
         let kind = bits.take(3)?;
         let mut width = || u32::try_from(bits.varying(5)?).ok();
         Some(match kind {
            1 => Part::Exact(width()?),
            2 => Part::Varying(width()?),
            3 => Part::List,
            4 => Part::Exact(LETTER),
            5 => Part::Blob,
            _ => return None,
         })
      });
      Some(Self(parts.collect::<Option<_>>()?))
   }

   fn read_record<'a>(&self, bits: &mut Bits<'a>) -> Option<Record<'a>> {
      const LEN_WIDTH: u32 = 6;
      let (mut words, mut blob) = (Vec::new(), None);
      let mut parts = self.0.iter().copied();
      while let Some(part) = parts.next() {
         match part {
            Part::List => {
               let each = parts.next()?;
               for _ in 0..bits.varying(LEN_WIDTH)? {
                  words.push(bits.scalar(each)?);
               }
            },
            Part::Blob => {
               let len = usize::try_from(bits.varying(LEN_WIDTH)?).ok()?;
               blob = Some(bits.blob(len)?);
            },
            scalar => words.push(bits.scalar(scalar)?),
         }
      }
      let code = *words.first()?;
      words.remove(0);
      Some(Record { code, words, blob })
   }
}

struct Header {
   id:    u64,
   width: u32,
   end:   usize,
}

struct Bits<'a> {
   bytes: &'a [u8],
   at:    usize,
}

impl<'a> Bits<'a> {
   fn header(&mut self) -> Option<Header> {
      let (id, width) = (self.varying(8)?, self.varying(4)?);
      self.align();
      let words = usize::try_from(self.take(32)?).ok()?;
      Some(Header {
         id,
         width: u32::try_from(width).ok()?,
         end: self.at + words * 32,
      })
   }
   fn take(&mut self, width: u32) -> Option<u64> {
      let end = self.at + usize::try_from(width).ok().filter(|&width| width <= 64)?;
      let held = self.bytes.get(self.at / 8..end.div_ceil(8))?;
      let word = held
         .iter()
         .rev()
         .fold(0_u128, |word, &byte| word << 8 | u128::from(byte));
      let value = word >> (self.at % 8) & ((1 << width) - 1);
      self.at = end;
      u64::try_from(value).ok()
   }

   fn varying(&mut self, width: u32) -> Option<u64> {
      let low = (2..=32).contains(&width).then(|| width - 1)?;
      let (mut value, mut shift) = (0, 0);
      while shift < u64::BITS {
         let piece = self.take(width)?;
         let more = piece >> low;
         value |= (piece ^ more << low) << shift;
         if more == 0 {
            return Some(value);
         }
         shift += low;
      }
      None
   }

   fn scalar(&mut self, part: Part) -> Option<u64> {
      let width = match part {
         Part::List | Part::Blob => return None,
         Part::Constant(value) => return Some(value),
         Part::Varying(width) => return self.varying(width),
         Part::Exact(width) => width,
      };
      self.take(width)
   }

   fn blob(&mut self, len: usize) -> Option<&'a [u8]> {
      self.align();
      let start = self.at / 8;
      let blob = self.bytes.get(start..start.checked_add(len)?)?;
      self.at += len * 8;
      self.align();
      Some(blob)
   }

   const fn align(&mut self) {
      self.at = self.at.next_multiple_of(32);
   }
}

#[cfg(test)]
mod tests {
   use super::Bits;

   #[test]
   fn a_number_goes_on_while_its_top_bit_is_set() {
      let numbers: [(&[u8], u32, Option<u64>); 5] = [
         (&[0x1B], 6, Some(27)),
         (&[0xE4, 0], 6, Some(100)),
         (&[0xFF], 6, None),
         (&[0xFF], 1, None),
         (&[0xFF; 8], 33, None),
      ];
      for (bytes, width, number) in numbers {
         assert_eq!(Bits { bytes, at: 0 }.varying(width), number, "{bytes:x?}");
      }
   }

   #[test]
   fn a_block_ends_behind_its_words() {
      let bytes = &[8, 4, 0, 0, 2, 0, 0, 0];
      let header = Bits { bytes, at: 0 }.header().unwrap();
      assert_eq!((header.id, header.width, header.end), (8, 4, 128));
   }
}
