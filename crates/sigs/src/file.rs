use std::{
   borrow::Cow,
   num::TryFromIntError,
};

use phoenix_hook::image::Image;

mod elf;
mod macho;
mod pe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
   Aarch64,
   X86_64,
}

#[derive(Debug, flub::Error)]
#[error("{path}: {fault}")]
pub struct FileTrouble {
   path:  String,
   fault: Fault,
}

#[derive(Debug, flub::Error)]
enum Fault {
   #[error("neither an ELF nor a PE nor a Mach-O file")]
   Unknown,
   #[error("{0}")]
   Broken(#[from] object::Error),
   #[error("an address is too large: {0}")]
   Address(#[from] TryFromIntError),
   #[error("a part lies outside the file")]
   Truncated,
   #[error("code for machine {0:#x} cannot be read")]
   Machine(u32),
   #[error("no segment holds the relocation at {0:#x}")]
   Relocation(usize),
   #[error("packed relocations: {0}")]
   Packed(&'static str),
}

pub struct ProgramFile<'a> {
   image:   Image<'a>,
   machine: Machine,
   macho:   bool,
}

type Loaded<'a> = Result<(Image<'a>, Machine), Fault>;

impl<'a> ProgramFile<'a> {
   pub fn parse(path: &str, data: &'a [u8]) -> Result<Self, FileTrouble> {
      let macho = macho::is_macho(data);
      let loaded = if macho {
         macho::read(path, data)
      } else if pe::is_pe(data) {
         pe::read(path, data)
      } else {
         elf::read(path, data)
      };
      match loaded {
         Ok((image, machine)) => {
            Ok(Self {
               image,
               machine,
               macho,
            })
         },
         Err(fault) => {
            Err(FileTrouble {
               path: path.to_owned(),
               fault,
            })
         },
      }
   }

   #[must_use]
   pub const fn is_macho(&self) -> bool {
      self.macho
   }

   #[must_use]
   pub const fn machine(&self) -> Machine {
      self.machine
   }

   #[must_use]
   pub const fn image(&self) -> &Image<'a> {
      &self.image
   }
}

fn filled_up(bytes: &[u8], size: u64) -> Result<Cow<'_, [u8]>, Fault> {
   let mut bytes = Cow::Borrowed(bytes);
   let size = usize::try_from(size)?;
   if size != bytes.len() {
      bytes.to_mut().resize(size, 0);
   }
   Ok(bytes)
}
