use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Step,
   },
   locate::PatchOfCode,
   pick::Pick,
};

const INACCESSIBLE: &[u8] = b"discord_desktop_workspace::nav::inaccessible_link::Inaccessible";
const METHODS: [usize; 3] = [0x18, 0x20, 0x28];
const TEST_AL: [u8; 2] = [0x84, 0xC0];
const OR_AL_1: [u8; 2] = [0x0C, 0x01];
const ARM_NOP: u32 = 0xD503_201F;

pub fn opens_unknown_people(ix: &CodeMap<'_>) -> Found<PatchOfCode> {
   let is_user = Op::Imm {
      reg:   ix.isa.takes(1)?,
      value: 1,
   };
   let opens = ix.literal(INACCESSIBLE).callers();
   let for_users = opens.callers().filter(|func| {
      func.has(|op| op == is_user)
         && func.has(|op| op.goes_to().is_some_and(|target| opens.starts_with(target)))
   });
   let vtables = for_users
      .callers()
      .into_iter()
      .flat_map(|closure| ix.image.words_leading_to(closure.start))
      .flat_map(|slot| METHODS.map(|method| slot.wrapping_sub(method)));
   let site = vtables
      .flat_map(|vtable| ix.loaders(vtable..vtable + 1))
      .filter_map(|func| loaded_check(ix, &func))
      .agreed("checking for someone not loaded")?;
   match ix.isa {
      Isa::X86_64 { .. } => PatchOfCode::at(ix, site, &OR_AL_1),
      Isa::Aarch64 => PatchOfCode::at(ix, site, &ARM_NOP.to_le_bytes()),
   }
}

fn loaded_check(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let steps = func.steps();
   let after_calls = steps
      .windows(3)
      .filter(|three| three[0].op.callee().is_some());
   after_calls
      .map(|three| (&three[1], &three[2]))
      .find(|(test, branch)| skips_when_false(ix, test, branch))
      .map(|(test, _)| test.at)
}

fn skips_when_false(ix: &CodeMap<'_>, test: &Step, branch: &Step) -> bool {
   match ix.isa {
      Isa::Aarch64 => test.skips_on_zero(0),
      Isa::X86_64 { .. } => {
         ix.bytes(test.at) == Some(TEST_AL)
            && matches!(branch.native, Native::X86(iced_x86::Mnemonic::Je))
      },
   }
}
