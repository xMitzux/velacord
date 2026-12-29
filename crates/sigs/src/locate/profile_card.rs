use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      flow,
      op,
   },
   one,
};

const ACTION: &[u8] = b"profile::OpenAuthorPopout";
const WINDOW: &[u8] = b"discord_desktop_app_api::workspace::Workspace";
const RECORD_CODE: usize = 0x80;
const LABEL_CODE: usize = 0xC0;
const LEA_LEN: usize = 7;
const USER: isize = 0x40;
const BESIDE: isize = 0x50;
const SIZE: isize = 0x68;
const MOST_USERS: usize = 16;
const SETUP_STEPS: usize = 12;

type TypeId = [[u8; 8]; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProfileCard {
   pub open:        usize,
   pub window_kind: [u64; 2],
}

pub fn profile_card(ix: &CodeMap<'_>) -> Found<ProfileCard> {
   let mut opens = records(ix)
      .into_iter()
      .flat_map(|record| type_ids(ix, record))
      .flat_map(|id| listeners(ix, &id))
      .flat_map(|listener| handed_over(ix, &listener))
      .collect::<Vec<_>>();
   crate::distinct(&mut opens);
   Ok(ProfileCard {
      open:        one("profile card", &opens)?,
      window_kind: window_kind(ix)?,
   })
}

fn window_kind(ix: &CodeMap<'_>) -> Found<[u64; 2]> {
   let mut kinds = ix
      .text(WINDOW)
      .into_iter()
      .flat_map(|name| {
         ix.loaders(name..name + 1)
            .iter()
            .copied()
            .collect::<Vec<_>>()
      })
      .filter(|func| func.end - func.start <= LABEL_CODE)
      .flat_map(|func| type_ids_between(ix, func.start, func.end))
      .map(|id| {
         let mut kind = id.map(u64::from_le_bytes);
         kind.sort_unstable();
         kind
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut kinds);
   one("window kind", &kinds)
}

fn records(ix: &CodeMap<'_>) -> Vec<usize> {
   let mut sites = Vec::new();
   for name in ix.text(ACTION) {
      sites.extend(
         ix.loads_of(name..name + 1)
            .into_iter()
            .map(|(site, _)| site),
      );
      if matches!(ix.isa, Isa::X86_64 { win64: true }) {
         sites.extend(unlisted_loads(ix, name));
      }
   }
   sites
}

fn unlisted_loads(ix: &CodeMap<'_>, target: usize) -> Vec<usize> {
   let mut sites = Vec::new();
   for segment in ix
      .image
      .segments
      .iter()
      .filter(|segment| segment.holds_code)
   {
      let bytes = &segment.bytes[..];
      for at in memchr::memchr_iter(0x8D, bytes) {
         let Some(&[prefix, _, modrm, a, b, c, d]) = at
            .checked_sub(1)
            .and_then(|from| bytes.get(from..from + LEA_LEN))
         else {
            continue;
         };
         let site = segment.addr + at - 1;
         let away = i32::from_le_bytes([a, b, c, d]);
         if matches!(prefix, 0x48 | 0x4C)
            && modrm & 0xC7 == 5
            && (site + LEA_LEN).checked_add_signed(away as isize) == Some(target)
         {
            sites.push(site);
         }
      }
   }
   sites
}

fn type_ids(ix: &CodeMap<'_>, record: usize) -> Vec<TypeId> {
   type_ids_between(ix, record, record + RECORD_CODE)
}

fn type_ids_between(ix: &CodeMap<'_>, start: usize, end: usize) -> Vec<TypeId> {
   let mut ids = Vec::new();
   let mut half = None;
   for step in op::decode(ix.image, ix.isa, start, end) {
      match step.op {
         Op::Ret => break,
         Op::Imm { value, .. } if value > u64::from(u32::MAX) => {
            match half.take() {
               Some(first) => ids.push([first, value.to_le_bytes()]),
               None => half = Some(value.to_le_bytes()),
            }
         },
         Op::Addr { target, .. } | Op::Global { target, .. } | Op::VecGlobal { target, .. }
            if !ix.image.is_code(target) =>
         {
            if let Some((&[first, second], [])) = ix
               .image
               .read(target, 16)
               .map(<[u8]>::as_chunks::<8>)
               .and_then(|(words, rest)| Some((words.first_chunk::<2>()?, rest)))
            {
               ids.push([first, second]);
            }
         },
         _ => {},
      }
   }
   ids.retain(|id| id.iter().all(|word| !word.is_ascii() && !word.contains(&0)));
   ids
}

fn listeners<'ix>(ix: &'ix CodeMap<'ix>, id: &TypeId) -> Vec<Func<'ix>> {
   let mut users = ix
      .text(id.as_flattened())
      .into_iter()
      .flat_map(|copy| {
         ix.loaders(copy..copy + 1)
            .iter()
            .copied()
            .collect::<Vec<_>>()
      })
      .chain(ix.holding(id).iter().copied())
      .collect::<Vec<_>>();
   users.sort_unstable_by_key(|user| user.start);
   users.dedup_by_key(|user| user.start);
   if users.len() > MOST_USERS {
      users.clear();
   }
   users
}

fn ways_to(ix: &CodeMap<'_>, code: usize) -> Vec<usize> {
   let mut ways = ix.image.pointers_to(code);
   ways.push(code);
   ways
}

fn handed_over(ix: &CodeMap<'_>, listener: &Func<'_>) -> Vec<usize> {
   let mut opens = Vec::new();
   let registrars = ix.funcs(
      ways_to(ix, listener.start)
         .into_iter()
         .flat_map(|way| ix.loads_of(way..way + 1))
         .map(|(site, _)| site),
   );
   for registrar in registrars.iter() {
      let ways = ways_to(ix, registrar.start);
      let sites = ways
         .iter()
         .flat_map(|&way| ix.loads_of(way..way + 1))
         .map(|(site, _)| site)
         .chain(ix.call_sites(registrar.start));
      for site in sites.collect::<Vec<_>>() {
         if let Some(open) = ix
            .function(site)
            .and_then(|caller| second_argument(ix, &caller, site))
            && ix
               .function(open)
               .is_some_and(|func| func.start == open && takes_the_action(ix, &func))
         {
            opens.push(open);
         }
      }
   }
   opens
}

fn second_argument(ix: &CodeMap<'_>, caller: &Func<'_>, site: usize) -> Option<usize> {
   let second = ix.isa.arg(1)?;
   let steps = caller.steps();
   let call = steps.iter().position(|step| step.at == site)?;
   let set = steps[..call]
      .iter()
      .rev()
      .take(SETUP_STEPS)
      .find(|step| step.writes & 1 << second != 0)?;
   let code = match set.op {
      Op::Addr { target, .. } => target,
      Op::Global {
         target,
         store: false,
      } => ix.image.read_usize(target)?,
      _ => return None,
   };
   ix.image.is_code(code).then_some(code)
}

fn takes_the_action(ix: &CodeMap<'_>, open: &Func<'_>) -> bool {
   let Some(action) = ix.isa.arg(1) else {
      return false;
   };
   let mut read = Vec::new();
   flow::follow(ix.isa, &open.flat_steps(), action, |step, is_action| {
      let (base, disp, size, count) = match step.op {
         Op::Load {
            base, disp, size, ..
         }
         | Op::VecLoad {
            base, disp, size, ..
         }
         | Op::CmpMem {
            base, disp, size, ..
         } => (base, disp, size, 1),
         Op::LoadPair {
            base, disp, size, ..
         }
         | Op::LoadWidePair {
            base, disp, size, ..
         } => (base, disp, size, 2),
         _ => return,
      };
      if is_action(base) {
         read.push((disp, disp + isize::from(size) * count));
      }
   });
   let reads = |at: isize| read.iter().any(|&(from, to)| from <= at && at < to);
   [USER, BESIDE].into_iter().all(reads) && read.iter().all(|&(_, to)| to <= SIZE)
}
