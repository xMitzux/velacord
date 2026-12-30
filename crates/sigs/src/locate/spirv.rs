use std::collections::HashMap;

use phoenix_hook::image::Image;

const MAGIC: [u8; 4] = [0x03, 0x02, 0x23, 0x07];
const MAJOR: u32 = 1;
const LARGEST_BOUND: u32 = 0x10_0000;
const MOST_WORDS: usize = 0x10_0000;

const ENTRY_POINT_OP: u32 = 15;
const OP_TYPE_STRUCT: u32 = 30;
const OP_FUNCTION: u32 = 54;
const OP_MEMBER_DECORATE: u32 = 72;
const DECORATION_OFFSET: u32 = 35;

pub fn reflects(image: &Image<'_>, entry: &[u8], offsets: &[u32]) -> bool {
   image
      .search_data(&MAGIC)
      .into_iter()
      .filter_map(|at| Module::parse(image, at))
      .any(|module| module.entries.iter().any(|name| name == entry) && module.knows_struct(offsets))
}

#[derive(Default)]
struct Module {
   entries: Vec<Vec<u8>>,
   members: HashMap<u32, usize>,
   offsets: HashMap<(u32, u32), u32>,
}

impl Module {
   fn parse(image: &Image<'_>, at: usize) -> Option<Self> {
      let word = |at: usize| {
         image
            .read(at, 4)
            .and_then(|bytes| Some(u32::from_le_bytes(bytes.try_into().ok()?)))
      };
      let version = word(at + 4)?;
      let bound = word(at + 12)?;
      if version >> 16 != MAJOR || bound == 0 || bound > LARGEST_BOUND || word(at + 16)? != 0 {
         return None;
      }
      let mut module = Self::default();
      let mut next = at + 20;
      for _ in 0..MOST_WORDS {
         let head = word(next)?;
         let (op, count) = (head & 0xFFFF, usize::try_from(head >> 16).ok()?);
         if count == 0 {
            return None;
         }
         let words = (0..count)
            .map(|n| word(next + 4 * n))
            .collect::<Option<Vec<_>>>()?;
         match op {
            ENTRY_POINT_OP if count > 3 => {
               let bytes = words[3..]
                  .iter()
                  .flat_map(|word| word.to_le_bytes())
                  .collect::<Vec<_>>();
               let name = &bytes[..bytes.iter().position(|&b| b == 0)?];
               module.entries.push(name.to_vec());
            },
            OP_TYPE_STRUCT if count >= 2 => {
               module.members.insert(words[1], count - 2);
            },
            OP_MEMBER_DECORATE if count == 5 && words[3] == DECORATION_OFFSET => {
               module.offsets.insert((words[1], words[2]), words[4]);
            },
            OP_FUNCTION => return Some(module),
            _ => {},
         }
         next += 4 * count;
      }
      None
   }

   fn knows_struct(&self, offsets: &[u32]) -> bool {
      self.members.iter().any(|(&id, &count)| {
         count == offsets.len()
            && offsets
               .iter()
               .zip(0..)
               .all(|(&disp, member)| self.offsets.get(&(id, member)) == Some(&disp))
      })
   }
}
