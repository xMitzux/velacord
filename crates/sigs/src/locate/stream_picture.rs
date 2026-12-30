use std::collections::BTreeSet;

use super::stream::uses_numbers;
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
   },
   one,
};

const PAIRS: [u8; 32] = {
   let mut head = [0; 32];
   let rates = [60, 30, 15, 5];
   let mut row = 0;
   while row < rates.len() {
      head[row * 8 + 4] = rates[row];
      row += 1;
   }
   head
};
const PAIRS_LEN: usize = 18 * 8;
const LOW_BITRATE: u64 = 3_500_000;
const HIGH_BITRATE: u64 = 9_000_000;
const FLOOR_AND_START: u64 = (600_000 << 32) | 500_000;
const UPSCALER: &[u8] = b"enable-go-live-lanczos";
const MOST_MODE_BYTES: usize = 0x200;
const MOST_PLATFORM_BYTES: usize = 0x20;
const LEAST_PLATFORM_USERS: usize = 20;
const STEPS_IN_HEAD: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamShape {
   pub settle:    usize,
   pub is_stream: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamUpscale {
   pub mode:     usize,
   pub refresh:  usize,
   pub platform: usize,
}

fn starts(funcs: impl IntoIterator<Item = usize>) -> BTreeSet<usize> {
   funcs.into_iter().collect()
}

fn callers(ix: &CodeMap<'_>, at: usize) -> BTreeSet<usize> {
   ix.func(at)
      .map_or_default(|func| starts(func.callers().iter().map(|caller| caller.start)))
}

fn calls(ix: &CodeMap<'_>, at: usize) -> BTreeSet<usize> {
   ix.func(at).map_or_default(|func| starts(func.calls()))
}

fn size(ix: &CodeMap<'_>, at: usize) -> usize {
   ix.func(at).map_or(usize::MAX, |func| func.end - func.start)
}

pub fn shape(ix: &CodeMap<'_>) -> Found<StreamShape> {
   let bitrates = [LOW_BITRATE, HIGH_BITRATE];
   let builders = ix
      .image
      .search_data(&PAIRS)
      .into_iter()
      .flat_map(|table| ix.reads_of(table..table + PAIRS_LEN))
      .filter_map(|(site, _)| Some(ix.function(site)?.start))
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|&at| {
         ix.func(at).is_ok_and(|func| {
            uses_numbers(func, &bitrates) && uses_numbers(func, &[FLOOR_AND_START])
         })
      })
      .collect::<Vec<_>>();
   let builder = one("building the quality of a stream", &builders)?;
   let mut settles = Vec::new();
   for limiter in callers(ix, builder) {
      let users = callers(ix, limiter);
      if users.len() < 2 {
         continue;
      }
      let shared = users
         .iter()
         .map(|&user| calls(ix, user))
         .reduce(|kept, next| kept.intersection(&next).copied().collect())
         .unwrap_or_default();
      settles.extend(shared.into_iter().filter(|&at| {
         at != builder && ix.func(at).is_ok_and(|func| uses_numbers(func, &bitrates))
      }));
   }
   crate::distinct(&mut settles);
   let settle = one("stream quality for the encoder", &settles)?;
   Ok(StreamShape {
      settle,
      is_stream: stream_flag(ix, ix.func(settle)?)?,
   })
}

fn stream_flag(ix: &CodeMap<'_>, func: Func<'_>) -> Found<isize> {
   let connection = ix
      .isa
      .arg(1)
      .ok_or("the second argument isn't in a register")?;
   let mut kept = vec![connection];
   for step in func.head(STEPS_IN_HEAD) {
      match step.op {
         Op::Move { dst, src } if kept.contains(&src) => kept.push(dst),
         Op::CmpMem {
            base,
            disp,
            size: 1,
            ..
         }
         | Op::TestMem {
            base,
            disp,
            size: 1,
            ..
         }
         | Op::Load {
            base,
            disp,
            size: 1,
            ..
         } if kept.contains(&base) => return Ok(disp),
         _ => {},
      }
   }
   Err("nothing tells a stream from a camera".into())
}

pub fn upscale(ix: &CodeMap<'_>) -> Found<StreamUpscale> {
   let modes = ix
      .literal(UPSCALER)
      .iter()
      .flat_map(|names| callers(ix, names.start))
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|&at| size(ix, at) <= MOST_MODE_BYTES && callers(ix, at).len() == 2)
      .collect::<Vec<_>>();
   let mode = one("stream upscaler choice", &modes)?;
   let mut users = callers(ix, mode)
      .into_iter()
      .map(|at| (callers(ix, at).len(), at))
      .collect::<Vec<_>>();
   users.sort_unstable();
   let [(few, read), (many, refresh)] = users[..] else {
      return Err(format!("stream upscaler choice has {} users", users.len()));
   };
   if few == many {
      return Err("two functions could renew the stream upscaler".into());
   }
   let shared = calls(ix, refresh);
   let platforms = calls(ix, read)
      .into_iter()
      .filter(|at| {
         !shared.contains(at)
            && size(ix, *at) <= MOST_PLATFORM_BYTES
            && calls(ix, *at).is_empty()
            && callers(ix, *at).len() >= LEAST_PLATFORM_USERS
      })
      .collect::<Vec<_>>();
   Ok(StreamUpscale {
      mode,
      refresh,
      platform: one("platform kind", &platforms)?,
   })
}
