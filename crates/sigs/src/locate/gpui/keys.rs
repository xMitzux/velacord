use phoenix_hook::image::Format;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct KeystrokeDispatch {
   pub handler:    usize,
   pub drop_event: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct KeyDown {
   pub tag:     u32,
   pub name:    usize,
   pub typed:   usize,
   pub with:    HeldKeys,
   pub repeats: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct HeldKeys {
   pub ctrl:   usize,
   pub alt:    usize,
   pub shift:  usize,
   pub system: usize,
}

pub const KEY_DOWN: KeyDown = KeyDown {
   tag:     7,
   name:    8,
   typed:   32,
   with:    HeldKeys {
      ctrl:   56,
      alt:    57,
      shift:  58,
      system: 59,
   },
   repeats: 64,
};

type Parts = &'static [(usize, &'static [u8])];

struct Shape {
   built_in:    usize,
   builds_key:  fn(&[u8]) -> bool,
   drops_event: Parts,
}

const WINDOWS: Shape = Shape {
   built_in:    104,
   builds_key:  |code| {
      holds(code, &[
         (0, &[0x0F, 0xB6, 0x8D]),
         (7, &[0x88, 0x8D, 0x44, 0x01, 0, 0]),
         (19, &[0x89, 0x8D, 0x40, 0x01, 0, 0]),
         (29, &[0x0F, 0x11, 0x85, 0x10, 0x01, 0, 0]),
         (40, &[0x48, 0x89, 0x8D, 0x20, 0x01, 0, 0]),
         (65, &[0x66, 0xC7, 0x85, 0x48, 0x01, 0, 0, 0, 0]),
         (74, &[0xC7, 0x85, 0x08, 0x01, 0, 0, 7, 0, 0, 0]),
      ])
   },
   drops_event: &[
      (0, &[0x8B, 0x01, 0x41, 0x89, 0xC0, 0x41, 0x83, 0xE8, 7]),
      (18, &[0x85, 0xD2, 0x74]),
      (22, &[0x83, 0xFA, 1]),
   ],
};

const LINUX: Shape = Shape {
   built_in:    96,
   builds_key:  |code| {
      holds(code, &[
         (0, &[0x0F, 0xB6, 0x4C, 0x24, 0x4C]),
         (5, &[0x88, 0x8C, 0x24, 0x8C, 0, 0, 0]),
         (12, &[0x8B, 0x4C, 0x24, 0x48]),
         (16, &[0x89, 0x8C, 0x24, 0x88, 0, 0, 0]),
         (67, &[0x66, 0xC7, 0x84, 0x24, 0x90, 0, 0, 0, 0, 0]),
         (77, &[0xC7, 0x44, 0x24, 0x50, 7, 0, 0, 0]),
         (85, &[0x48, 0x8D, 0x74, 0x24, 0x50]),
         (90, &[0x4C, 0x89, 0xF7, 0x4C, 0x89, 0xFA]),
      ])
   },
   drops_event: &[(0, &[0x8B, 0x07, 0x89, 0xC2, 0x83, 0xEA, 7, 0xB9])],
};

const MACOS_X86: Shape = Shape {
   built_in:    128,
   builds_key:  |code| {
      const COPIES_FLAGS: Parts = &[
         (0, &[0x0F, 0xB6, 0x4D, 0xBC]),
         (4, &[0x88, 0x8D, 0x1C, 0xFF, 0xFF, 0xFF]),
         (10, &[0x8B, 0x4D, 0xB8]),
         (13, &[0x89, 0x8D, 0x18, 0xFF, 0xFF, 0xFF]),
      ];
      let sets_tag = holds(code, &[
         (96, &[0x66, 0xC7, 0x85, 0x20, 0xFF, 0xFF, 0xFF, 0, 0]),
         (105, &[0xC7, 0x85, 0xE0, 0xFE, 0xFF, 0xFF, 7, 0, 0, 0]),
         (115, &[0x48, 0x8D, 0xB5, 0xE0, 0xFE, 0xFF, 0xFF]),
         (122, &[0x4C, 0x89, 0xF7]),
      ]) && code.ends_with(&[0x4C, 0x89, 0xFA]);
      sets_tag && (0..code.len()).any(|at| holds(&code[at..], COPIES_FLAGS))
   },
   drops_event: &[
      (0, &[0x55, 0x48, 0x89, 0xE5]),
      (4, &[0x8B, 0x07, 0x89, 0xC2, 0x83, 0xEA, 7]),
   ],
};

const MACOS_ARM64: Shape = Shape {
   built_in:    KEY_WORDS.len() * 4,
   builds_key:  |code| {
      let words = code
         .as_chunks::<4>()
         .0
         .iter()
         .map(|word| u32::from_le_bytes(*word));
      let changes = words.zip(KEY_WORDS).map(|(word, (built, free))| {
         let change = word ^ built;
         (change & !free == 0).then_some(change)
      });
      let Some(changes) = changes.collect::<Option<Vec<_>>>() else {
         return false;
      };
      matches!(changes[..], [_, _, _, _, first, _, _, second, ..] if first == second)
   },
   drops_event: &[
      (0, &[0x08, 0x00, 0x40, 0xB9, 0x09, 0x1D, 0x00, 0x51]),
      (8, &[0xAA, 0x01, 0x80, 0x52, 0x1F, 0x19, 0x00, 0x71]),
   ],
};

const ARM64_FRAME: &[u8] = &[
   0xF4, 0x4F, 0xBE, 0xA9, 0xFD, 0x7B, 0x01, 0xA9, 0xFD, 0x43, 0x00, 0x91,
];

const RN: u32 = 0x1F << 5;
const RM: u32 = 0x1F << 16;

const KEY_WORDS: [(u32, u32); 15] = [
   (0xB814_83A9, 0),
   (0x3940_F3E9, 0),
   (0x3814_C3A9, 0),
   (0x3DC0_2EE0, RN),
   (0x3C80_82C0, RN),
   (0xF940_93E9, 0),
   (0x3DC0_1BE0, 0),
   (0x3C82_82C0, RN),
   (0xA932_A3A9, 0),
   (0x7815_03BF, 0),
   (0x5280_00E8, 0),
   (0xB811_03A8, 0),
   (0xD103_C3A1, 0),
   (0xAA14_03E0, RM),
   (0xAA15_03E2, RM),
];

fn holds(code: &[u8], parts: &[(usize, &[u8])]) -> bool {
   parts
      .iter()
      .all(|&(at, bytes)| code.get(at..).is_some_and(|code| code.starts_with(bytes)))
}

impl Shape {
   fn builds_key(&self, ix: &CodeMap<'_>, caller: &Func<'_>, call: usize) -> bool {
      let from = call
         .checked_sub(self.built_in)
         .filter(|&from| from >= caller.start);
      let code = from.and_then(|from| ix.image.read(from, self.built_in));
      code.is_some_and(self.builds_key)
   }

   fn drops_event(&self, ix: &CodeMap<'_>, func: usize) -> bool {
      let framed =
         ix.isa == Isa::Aarch64 && ix.image.read(func, ARM64_FRAME.len()) == Some(ARM64_FRAME);
      let body = if framed {
         func + ARM64_FRAME.len()
      } else {
         func
      };
      self
         .drops_event
         .iter()
         .all(|&(at, bytes)| ix.image.read(body + at, bytes.len()) == Some(bytes))
   }

   fn dispatched_beside_arena(&self, ix: &CodeMap<'_>) -> Found<(usize, usize)> {
      let arena = ix.text_users(b"ArenaClearNeeded::clear called with a different ");
      let calls = arena.iter().flat_map(|caller| {
         let calls = caller.calls_at().into_iter();
         calls.filter(|&(call, _)| self.builds_key(ix, caller, call))
      });
      let drops = calls.flat_map(|(_, dispatch)| {
         let func = ix.func(dispatch);
         let callees = func.map_or_else(|_| Vec::new(), |func| func.calls());
         let drops = callees
            .into_iter()
            .filter(|&callee| self.drops_event(ix, callee));
         drops.map(move |drop_event| (dispatch, drop_event))
      });
      drops.agreed("keystroke dispatcher and its event")
   }
}

pub fn keystroke_dispatch(ix: &CodeMap<'_>) -> Found<KeystrokeDispatch> {
   let (handler, drop_event) = match (ix.isa, ix.image.format) {
      (Isa::X86_64 { win64: true }, Format::Pe) => windows_dispatch(ix),
      (Isa::X86_64 { win64: false }, Format::Elf) => LINUX.dispatched_beside_arena(ix),
      (Isa::X86_64 { win64: false }, Format::MachO) => MACOS_X86.dispatched_beside_arena(ix),
      (Isa::Aarch64, Format::MachO) => MACOS_ARM64.dispatched_beside_arena(ix),
      _ => Err("GPUI shortcuts have no locator for this platform".to_owned()),
   }?;
   Ok(KeystrokeDispatch {
      handler,
      drop_event,
   })
}

fn windows_dispatch(ix: &CodeMap<'_>) -> Found<(usize, usize)> {
   let names = ix.text(b"shiftcontrolaltplatformfunction").into_iter();
   let names = names.single("list of GPUI modifier names")?;
   let dispatch = ix.funcs(ix.uses(names)).one("keystroke dispatcher")?;
   let callees = dispatch.calls().into_iter();
   let drop_event = callees
      .filter(|&callee| WINDOWS.drops_event(ix, callee))
      .agreed("PlatformInput destructor")?;
   let hands_key = |caller: &Func<'_>| {
      let mut calls = caller.calls_at().into_iter();
      calls.any(|(call, callee)| callee == dispatch.start && WINDOWS.builds_key(ix, caller, call))
   };
   if dispatch.callers().iter().any(hands_key) {
      return Ok((dispatch.start, drop_event));
   }
   Err("no caller builds a key-down event the known way".to_owned())
}
