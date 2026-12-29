use object::{
   LittleEndian,
   Object as _,
   pe,
   read::pe::{
      ImageNtHeaders as _,
      ImageOptionalHeader as _,
      PeFile64,
   },
};
use phoenix_hook::image::{
   BuildId,
   Format,
   FunctionTable,
   Image,
   MappedPart,
   Pdata,
};

use super::{
   Binary,
   Fault,
   Machine,
   filled_up,
};

pub(super) fn is_pe(data: &[u8]) -> bool {
   data.starts_with(&pe::IMAGE_DOS_SIGNATURE.to_le_bytes())
}

pub(super) fn read<'a>(path: &str, data: &'a [u8]) -> Result<Binary<'a>, Fault> {
   let file = PeFile64::parse(data)?;
   let headers = file.nt_headers();
   let kind = headers.file_header().machine.get(LittleEndian);
   let machine = match kind {
      pe::IMAGE_FILE_MACHINE_ARM64 => Machine::Aarch64,
      pe::IMAGE_FILE_MACHINE_AMD64 => Machine::X86_64,
      other => return Err(Fault::Machine(other.0.into())),
   };
   let base = usize::try_from(headers.optional_header().image_base())?;
   let mut image = Image::new(path, Format::Pe);
   let functions = file.data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXCEPTION);
   let functions = functions.and_then(|table| {
      let [start, len] = [table.virtual_address, table.size].map(|word| word.get(LittleEndian));
      Pdata::new(kind.0, base, base + start as usize, len as usize)
   });
   image.table = functions.map_or(FunctionTable::Unlisted, FunctionTable::Pdata);
   if let Ok(Some(debug)) = file.pdb_info() {
      image.build_id = BuildId::from_bytes(&debug.guid());
   }
   for section in file.section_table().iter() {
      let flags = section.characteristics.get(LittleEndian).0;
      let allows = |flag: pe::SectionFlags| flags & flag.0 != 0;
      if !allows(pe::IMAGE_SCN_MEM_READ) {
         continue;
      }
      let bytes = section.pe_data(data)?;
      let size = u64::from(section.virtual_size.get(LittleEndian));
      image.segments.push(MappedPart {
         addr:       base + section.virtual_address.get(LittleEndian) as usize,
         bytes:      filled_up(bytes, size.max(bytes.len() as u64))?,
         holds_code: allows(pe::IMAGE_SCN_MEM_EXECUTE),
         writable:   allows(pe::IMAGE_SCN_MEM_WRITE),
      });
   }
   Ok(Binary { image, machine })
}
