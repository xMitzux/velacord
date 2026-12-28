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
   Arm,
}

#[derive(Debug, flub::Error)]
#[error("{path}: {fault}")]
pub struct FileError {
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
   #[error("the relocation at {0:#x} is outside every segment")]
   Relocation(usize),
   #[error("packed relocations: {0}")]
   Packed(&'static str),
}

pub struct Binary<'a> {
   image:   Image<'a>,
   machine: Machine,
}

pub enum BinaryFile<'a> {
   Elf(Binary<'a>),
   Pe(Binary<'a>),
   MachO(Binary<'a>),
}

impl<'a> BinaryFile<'a> {
   pub fn parse(path: &str, data: &'a [u8]) -> Result<Self, FileError> {
      let read = if pe::is_pe(data) {
         pe::read(path, data).map(Self::Pe)
      } else if macho::is_macho(data) {
         macho::read(path, data).map(Self::MachO)
      } else {
         elf::read(path, data).map(Self::Elf)
      };
      read.map_err(|fault| {
         FileError {
            path: path.to_owned(),
            fault,
         }
      })
   }

   const fn binary(&self) -> &Binary<'a> {
      match self {
         Self::Elf(binary) | Self::Pe(binary) | Self::MachO(binary) => binary,
      }
   }

   #[must_use]
   pub const fn machine(&self) -> Machine {
      self.binary().machine
   }

   #[must_use]
   pub const fn image(&self) -> &Image<'a> {
      &self.binary().image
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
