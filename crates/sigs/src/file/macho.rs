use std::borrow::Cow;

use object::{
   Endianness,
   macho,
   read::macho::{
      DyldChainedFixups,
      FatArch as _,
      Fixup,
      LoadCommandVariant,
      MachHeader as _,
      MachOFatFile32,
      Section as _,
      Segment as _,
   },
};
use phoenix_hook::image::{
   BuildId,
   Format,
   FunctionStarts,
   FunctionTable,
   Image,
   MappedPart,
};

use super::{
   Binary,
   Fault,
   Machine,
};

type Header = macho::MachHeader64<Endianness>;
type SegmentCommand = macho::SegmentCommand64<Endianness>;

pub(super) fn is_macho(data: &[u8]) -> bool {
   is_fat(data) || data.starts_with(&macho::MH_MAGIC_64.to_le_bytes())
}

fn is_fat(data: &[u8]) -> bool {
   data.starts_with(&macho::FAT_MAGIC.to_be_bytes())
}

pub(super) fn read<'a>(path: &str, data: &'a [u8]) -> Result<Binary<'a>, Fault> {
   if !is_fat(data) {
      return load(path, data);
   }
   let fat = MachOFatFile32::parse(data)?;
   let arches = fat.arches();
   let of = |kind: macho::CpuType| arches.iter().find(|arch| arch.cputype() == kind);
   let arch = of(macho::CPU_TYPE_ARM64).or_else(|| of(macho::CPU_TYPE_X86_64));
   match arch {
      Some(arch) => load(path, arch.data(data)?),
      None => {
         Err(Fault::Machine(
            arches.first().map_or(0, |arch| arch.cputype().0),
         ))
      },
   }
}

struct Loader<'a> {
   data:     &'a [u8],
   endian:   Endianness,
   image:    Image<'a>,
   on_disk:  Vec<Option<(usize, &'a [u8])>>,
   text:     u64,
   linkedit: Option<(u64, u64)>,
}

fn load<'a>(path: &str, data: &'a [u8]) -> Result<Binary<'a>, Fault> {
   let header = Header::parse(data, 0)?;
   let endian = header.endian()?;
   let machine = match header.cputype(endian) {
      macho::CPU_TYPE_ARM64 => Machine::Aarch64,
      macho::CPU_TYPE_X86_64 => Machine::X86_64,
      other => return Err(Fault::Machine(other.0)),
   };
   let mut loader = Loader {
      data,
      endian,
      image: Image::new(path, Format::MachO),
      on_disk: Vec::new(),
      text: 0,
      linkedit: None,
   };
   let (mut fixups, mut starts) = (None, None);
   for command in header.load_commands(endian, data, 0)? {
      match command?.variant()? {
         LoadCommandVariant::Segment64(segment, sections) => {
            match segment.name() {
               b"__TEXT" => loader.text = segment.vmaddr(endian),
               b"__LINKEDIT" => {
                  loader.linkedit = Some((segment.vmaddr(endian), segment.fileoff(endian)));
               },
               _ => {},
            }
            loader.segment(segment, sections)?;
         },
         LoadCommandVariant::LinkeditData(list) => {
            match list.cmd.get(endian) {
               macho::LC_DYLD_CHAINED_FIXUPS => fixups = Some(list.chained_fixups(endian, data)?),
               macho::LC_FUNCTION_STARTS => {
                  starts = Some((list.dataoff.get(endian), list.datasize.get(endian)));
               },
               _ => {},
            }
         },
         LoadCommandVariant::Uuid(id) if loader.image.build_id.is_none() => {
            loader.image.build_id = BuildId::from_bytes(&id.uuid);
         },
         _ => {},
      }
   }
   if let Some(fixups) = fixups {
      loader.fix_up(&fixups)?;
   }
   if let Some((disp, len)) = starts {
      loader.functions(disp, len)?;
   }
   Ok(Binary {
      image: loader.image,
      machine,
   })
}

impl<'a> Loader<'a> {
   fn segment(&mut self, segment: &SegmentCommand, sections: &'a [u8]) -> Result<(), Fault> {
      let endian = self.endian;
      let allows = |flag: macho::VmProt| segment.initprot(endian).0 & flag.0 != 0;
      let is_code = allows(macho::VM_PROT_EXECUTE);
      if is_code || segment.filesize(endian) == 0 {
         self.on_disk.push(None);
         return if segment.filesize(endian) == 0 {
            Ok(())
         } else {
            self.code(segment, sections)
         };
      }
      let bytes = segment.data(endian, self.data);
      let bytes = bytes.map_err(|()| Fault::Truncated)?;
      let mut mapped = bytes.to_vec();
      mapped.resize(segment.vmsize(endian).try_into()?, 0);
      self.on_disk.push(Some((self.image.segments.len(), bytes)));
      self.image.segments.push(MappedPart {
         addr:       segment.vmaddr(endian).try_into()?,
         bytes:      Cow::Owned(mapped),
         holds_code: false,
         writable:   allows(macho::VM_PROT_WRITE),
      });
      Ok(())
   }

   fn code(&mut self, segment: &SegmentCommand, sections: &'a [u8]) -> Result<(), Fault> {
      const INSTRUCTIONS: u32 =
         macho::S_ATTR_PURE_INSTRUCTIONS.0 | macho::S_ATTR_SOME_INSTRUCTIONS.0;
      let endian = self.endian;
      for section in segment.sections(endian, sections)? {
         let start = section.offset(endian) as usize;
         let end = start.checked_add(section.size(endian).try_into()?);
         let bytes = end.and_then(|end| self.data.get(start..end));
         self.image.segments.push(MappedPart {
            addr:       section.addr(endian).try_into()?,
            bytes:      Cow::Borrowed(bytes.ok_or(Fault::Truncated)?),
            holds_code: section.flags(endian).0 & INSTRUCTIONS != 0,
            writable:   false,
         });
      }
      Ok(())
   }

   fn fix_up(&mut self, fixups: &DyldChainedFixups<'a, Endianness>) -> Result<(), Fault> {
      for chain in fixups.segments(self.endian)? {
         let chain = chain?;
         let Some(&Some((mapped, bytes))) = self.on_disk.get(chain.index() as usize) else {
            continue;
         };
         let mapped = self.image.segments[mapped].bytes.to_mut();
         for fixup in chain.fixups(self.endian, self.text, bytes) {
            let (at, fixup) = fixup?;
            let pointer = match fixup {
               Fixup::Rebase(rebase) => self.text + rebase.target_offset,
               _ => 0,
            };
            let at = usize::try_from(at)?;
            let word = mapped.get_mut(at..at + 8).ok_or(Fault::Truncated)?;
            word.copy_from_slice(&pointer.to_le_bytes());
         }
      }
      Ok(())
   }

   fn functions(&mut self, disp: u32, len: u32) -> Result<(), Fault> {
      let into = self.linkedit.and_then(|(addr, on_disk)| {
         let into = u64::from(disp).checked_sub(on_disk)?;
         Some(addr + into)
      });
      if let Some(list) = into {
         let starts = FunctionStarts::new(list.try_into()?, len as usize, self.text.try_into()?);
         self.image.table = FunctionTable::Starts(starts);
      }
      Ok(())
   }
}
