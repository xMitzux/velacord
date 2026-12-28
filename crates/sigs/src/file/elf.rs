use object::{
   Endianness,
   elf,
   read::elf::{
      FileHeader,
      ProgramHeader as _,
      SectionHeader as _,
   },
};
use phoenix_hook::image::{
   BuildId,
   Format,
   FunctionTable,
   Image,
   Segment,
   Unwind,
};

use super::{
   Binary,
   Fault,
   Machine,
   filled_up,
};

struct Relocation {
   at:    usize,
   value: u64,
}

pub(super) fn read<'a>(path: &str, data: &'a [u8]) -> Result<Binary<'a>, Fault> {
   const CLASS_AT: usize = 4;
   match data.get(CLASS_AT).copied().map(elf::FileClass) {
      Some(elf::ELFCLASS32) => load::<elf::FileHeader32<Endianness>>(path, data),
      Some(elf::ELFCLASS64) => load::<elf::FileHeader64<Endianness>>(path, data),
      _ => Err(Fault::Unknown),
   }
}

fn load<'a, Elf>(path: &str, data: &'a [u8]) -> Result<Binary<'a>, Fault>
where
   Elf: FileHeader<Endian = Endianness>,
{
   let header = Elf::parse(data)?;
   let endian = header.endian()?;
   let (machine, relative) = match header.e_machine(endian) {
      elf::EM_AARCH64 => (Machine::Aarch64, Some(elf::R_AARCH64_RELATIVE.0)),
      elf::EM_X86_64 => (Machine::X86_64, Some(elf::R_X86_64_RELATIVE.0)),
      elf::EM_ARM => (Machine::Arm, None),
      other => return Err(Fault::Machine(other.0.into())),
   };
   let mut image = Image::new(path, Format::Elf);
   image.pointer_width = if machine == Machine::Arm { 4 } else { 8 };
   for part in header.program_headers(endian, data)? {
      let bytes = part.data(endian, data).map_err(|()| Fault::Truncated)?;
      let addr = usize::try_from(part.p_vaddr(endian).into())?;
      match part.p_type(endian) {
         elf::PT_LOAD => {
            let allows = |flag: elf::ProgramFlags| part.p_flags(endian).0 & flag.0 != 0;
            image.segments.push(Segment {
               addr,
               bytes: filled_up(bytes, part.p_memsz(endian).into())?,
               executable: allows(elf::PF_X),
               writable: allows(elf::PF_W),
            });
         },
         elf::PT_GNU_EH_FRAME => image.table = FunctionTable::Unwind(Unwind::new(addr)),
         elf::PT_NOTE if image.build_id.is_none() => image.build_id = BuildId::from_notes(bytes),
         _ => {},
      }
   }
   if let Some(relative) = relative {
      for section in header.sections(endian, data)?.iter() {
         let read = match section.sh_type(endian) {
            elf::SHT_RELA => plain,
            elf::SHT_ANDROID_RELA => packed,
            _ => continue,
         };
         for relocation in read(section.data(endian, data)?, relative)? {
            apply(&mut image, &relocation)?;
         }
      }
   }
   Ok(Binary { image, machine })
}

fn apply(image: &mut Image<'_>, relocation: &Relocation) -> Result<(), Fault> {
   let at = relocation.at;
   let mut segments = image.segments.iter_mut();
   let word = segments
      .find(|segment| segment.contains(at))
      .and_then(|segment| {
         let from = at - segment.addr;
         segment.bytes.to_mut().get_mut(from..from + 8)
      });
   let word = word.ok_or(Fault::Relocation(at))?;
   word.copy_from_slice(&relocation.value.to_le_bytes());
   Ok(())
}

const fn is_kind(info: u64, kind: u32) -> bool {
   info & 0xFFFF_FFFF == kind as u64
}

fn plain(bytes: &[u8], relative: u32) -> Result<Vec<Relocation>, Fault> {
   let words = bytes.as_chunks::<8>().0.as_chunks::<3>().0.iter();
   let relocations = words.map(|entry| entry.map(u64::from_le_bytes));
   let relocations = relocations.filter(|&[_, info, _]| is_kind(info, relative));
   let relocations = relocations.map(|[at, _, value]| {
      Ok(Relocation {
         at: at.try_into()?,
         value,
      })
   });
   relocations.collect()
}

struct Numbers<'a>(&'a [u8]);

impl Numbers<'_> {
   fn next(&mut self) -> Result<i64, Fault> {
      const MORE: u8 = 0x80;
      const NEGATIVE: u8 = 0x40;
      let mut number = 0;
      for shift in (0..i64::BITS).step_by(7) {
         let (&byte, rest) = self
            .0
            .split_first()
            .ok_or(Fault::Packed("the list ends early"))?;
         self.0 = rest;
         number |= i64::from(byte & !MORE) << shift;
         if byte & MORE == 0 {
            let filled = shift + 7;
            let is_negative = byte & NEGATIVE != 0 && filled < i64::BITS;
            return Ok(if is_negative {
               number | -1 << filled
            } else {
               number
            });
         }
      }
      Err(Fault::Packed("a number has too many bytes"))
   }

   fn next_if(&mut self, given: bool) -> Result<Option<i64>, Fault> {
      given.then(|| self.next()).transpose()
   }
}

fn packed(bytes: &[u8], relative: u32) -> Result<Vec<Relocation>, Fault> {
   const SAME_INFO: i64 = 1;
   const SAME_STEP: i64 = 2;
   const SAME_VALUE: i64 = 4;
   const WITH_VALUE: i64 = 8;
   let list = bytes.strip_prefix(b"APS2");
   let mut numbers = Numbers(list.ok_or(Fault::Packed("not in the APS2 format"))?);
   let mut left = numbers.next()?;
   let mut at = numbers.next()?;
   let mut value = 0;
   let mut relocations = Vec::new();
   while left > 0 {
      let group = numbers.next()?;
      let flags = numbers.next()?;
      let step = numbers.next_if(flags & SAME_STEP != 0)?;
      let info = numbers.next_if(flags & SAME_INFO != 0)?;
      let has_value = flags & WITH_VALUE != 0;
      let shares_value = flags & SAME_VALUE != 0;
      value += numbers
         .next_if(has_value && shares_value)?
         .unwrap_or_default();
      for _ in 0..group {
         at += step.map_or_else(|| numbers.next(), Ok)?;
         let info = info.map_or_else(|| numbers.next(), Ok)?;
         value += numbers
            .next_if(has_value && !shares_value)?
            .unwrap_or_default();
         if is_kind(info.cast_unsigned(), relative) {
            relocations.push(Relocation {
               at:    at.try_into()?,
               value: if has_value { value.cast_unsigned() } else { 0 },
            });
         }
      }
      left -= group.max(0);
   }
   Ok(relocations)
}

#[cfg(test)]
mod tests {
   use super::*;

   const KIND: u32 = 8;

   fn listed(relocations: Result<Vec<Relocation>, Fault>) -> Vec<(usize, u64)> {
      let relocations = relocations.unwrap().into_iter();
      relocations.map(|found| (found.at, found.value)).collect()
   }

   #[test]
   fn plain_relocations_keep_only_the_relative_ones() {
      let entries = [[0x1000_u64, 8, 0x20], [0x1008, 6, 0x30], [
         0x1010,
         0x5_0000_0008,
         0x40,
      ]];
      let bytes = entries.into_iter().flatten().flat_map(u64::to_le_bytes);
      let found = listed(plain(&bytes.collect::<Vec<_>>(), KIND));
      assert_eq!(found, [(0x1000, 0x20), (0x1010, 0x40)]);
   }

   #[test]
   fn packed_relocations_unfold_their_groups() {
      let shared = [2, 0b1011, 8, 8, 0x10, 0x7F];
      let single = [1, 0, 0x30, 6];
      let bare = [1, 1, 8, 0x20];
      let list = b"APS2"
         .iter()
         .chain(&[4, 0x80, 0x01])
         .chain(&shared)
         .chain(&single)
         .chain(&bare);
      let found = listed(packed(&list.copied().collect::<Vec<_>>(), KIND));
      assert_eq!(found, [(0x88, 0x10), (0x90, 0x0F), (0xE0, 0)]);
   }

   #[test]
   fn packed_relocations_that_end_early_are_refused() {
      assert!(matches!(packed(b"APS1", KIND), Err(Fault::Packed(_))));
      assert!(matches!(packed(b"APS2\x01", KIND), Err(Fault::Packed(_))));
      let endless = [b"APS2".as_slice(), &[0xFF; 12]].concat();
      assert!(matches!(packed(&endless, KIND), Err(Fault::Packed(_))));
   }
}
