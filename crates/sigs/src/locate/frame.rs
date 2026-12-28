use std::fmt;

use iced_x86::Register;
use phoenix_hook::x86::Abi;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub enum Frame {
   Reg(Register),
   Stack,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename = "Frame")]
enum Stored {
   Reg(u8),
   Stack,
}

impl From<Frame> for Stored {
   fn from(frame: Frame) -> Self {
      match frame {
         Frame::Reg(register) => Self::Reg(register as u8),
         Frame::Stack => Self::Stack,
      }
   }
}

impl TryFrom<Stored> for Frame {
   type Error = iced_x86::IcedError;

   fn try_from(stored: Stored) -> Result<Self, Self::Error> {
      match stored {
         Stored::Reg(number) => Register::try_from(usize::from(number)).map(Self::Reg),
         Stored::Stack => Ok(Self::Stack),
      }
   }
}

impl Frame {
   #[must_use]
   pub const fn of(abi: Abi) -> Self {
      match abi {
         Abi::SysV => Self::Stack,
         Abi::Win64 => Self::Reg(Register::RBP),
      }
   }

   #[must_use]
   pub fn island(self, arg: Register) -> Vec<u8> {
      const REX_W: u8 = 0x48;
      const MOV: u8 = 0x89;
      const LEA: u8 = 0x8D;
      const BEHIND_RETURN: [u8; 2] = [0x24, 8];
      let split = |register: Register| {
         let number = register.number().to_le_bytes()[0];
         (number >> 3 & 1, number & 7)
      };
      let (arg_high, arg) = split(arg);
      match self {
         Self::Stack => {
            let load = [REX_W | arg_high << 2, LEA, 0x44 | arg << 3];
            [&load[..], &BEHIND_RETURN].concat()
         },
         Self::Reg(frame) => {
            let (frame_high, frame) = split(frame);
            vec![
               REX_W | frame_high << 2 | arg_high,
               MOV,
               0xC0 | frame << 3 | arg,
            ]
         },
      }
   }
}

impl fmt::Display for Frame {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      let register = match self {
         Self::Reg(register) => *register,
         Self::Stack => Register::RSP,
      };
      out.write_str(&format!("{register:?}").to_lowercase())
   }
}

#[cfg(test)]
mod tests {
   use phoenix_hook::x86::disasm;

   use super::*;

   #[test]
   fn an_island_passes_the_frame_in_any_argument() {
      let frames = [
         (Frame::Reg(Register::RBP), Register::R9, "mov r9,rbp"),
         (Frame::Reg(Register::RBP), Register::R8, "mov r8,rbp"),
         (Frame::Reg(Register::RBX), Register::RCX, "mov rcx,rbx"),
         (Frame::Reg(Register::R14), Register::RCX, "mov rcx,r14"),
         (Frame::Stack, Register::RCX, "lea rcx,[rsp+8]"),
         (Frame::Stack, Register::RDX, "lea rdx,[rsp+8]"),
         (Frame::Stack, Register::R9, "lea r9,[rsp+8]"),
      ];
      for (frame, arg, expected) in frames {
         let code = frame.island(arg);
         let lines = disasm(&code, 0, usize::MAX);
         let [line] = &lines[..] else {
            panic!("{expected} takes {} instructions", lines.len());
         };
         assert_eq!((line.text.as_str(), line.len), (expected, code.len()));
      }
   }

   #[test]
   fn frames_are_named_and_stored() {
      let frames = [(Abi::SysV, "rsp"), (Abi::Win64, "rbp")];
      for (abi, name) in frames {
         let frame = Frame::of(abi);
         assert_eq!(frame.to_string(), name);
         assert_eq!(Frame::try_from(Stored::from(frame)).ok(), Some(frame));
      }
   }
}
