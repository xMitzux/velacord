use std::collections::{
   BTreeSet,
   HashSet,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
   },
   locate::stack_arity,
};

const JOIN_VOICE_RUN_OP: &[u8] = b"discord_desktop_voice::voice::op_runner::run<discord_desktop_voice::voice::op_runner::account_join_op_then<discord_desktop_voice::voice::joins::join_voice_channel_with";
const JOIN_VOICE_OP: &[u8] =
   b"discord_desktop_voice::voice::op_runner::account_op_async<discord_desktop_voice::voice::joins::join_voice_channel";
const JOIN_VOICE_THEN_OP: &[u8] =
   b"discord_desktop_voice::voice::op_runner::account_op_async<discord_desktop_voice::voice::op_runner::account_op_then<discord_desktop_voice::voice::joins::join_voice_channel";
const JOIN_VOICE_LABEL: &[u8] = b"join voice";
const MAX_RUN_HOPS: usize = 4;
const MAX_JOIN_ARGS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VoiceJoin {
   pub joins:       Vec<usize>,
   pub channel_arg: usize,
}

pub fn voice_join(ix: &Index<'_>) -> Found<VoiceJoin> {
   let labelled = ix
      .literal(JOIN_VOICE_LABEL)
      .iter()
      .map(|func| func.start)
      .collect::<HashSet<_>>();
   if labelled.is_empty() {
      return Err("no function loads the \"join voice\" label".to_owned());
   }

   let joins = run_joins(ix, &labelled)?;
   if !joins.is_empty() {
      return Ok(VoiceJoin {
         joins,
         channel_arg: 1,
      });
   }
   let joins = async_joins(ix, &labelled)?;
   if !joins.is_empty() {
      return Ok(VoiceJoin {
         joins,
         channel_arg: 4,
      });
   }
   Err("no \"join voice\" function reaches a join_voice_channel op".to_owned())
}

fn run_joins(ix: &Index<'_>, labelled: &HashSet<usize>) -> Found<Vec<usize>> {
   let mut joins = BTreeSet::new();
   let mut seen = HashSet::new();
   let mut frontier = ix
      .literal(JOIN_VOICE_RUN_OP)
      .iter()
      .copied()
      .collect::<Vec<_>>();
   for _ in 0..MAX_RUN_HOPS {
      let mut next = Vec::new();
      for func in &frontier {
         for caller in func.callers().iter() {
            if !seen.insert(caller.start) {
               continue;
            }
            if labelled.contains(&caller.start) {
               check_arity(ix, caller)?;
               joins.insert(caller.start);
            } else {
               next.push(*caller);
            }
         }
      }
      frontier = next;
   }
   Ok(joins.into_iter().collect())
}

fn async_joins(ix: &Index<'_>, labelled: &HashSet<usize>) -> Found<Vec<usize>> {
   let mut joins = BTreeSet::new();
   for op in ix
      .literal(JOIN_VOICE_OP)
      .iter()
      .chain(ix.literal(JOIN_VOICE_THEN_OP).iter())
   {
      for builder in op.callers().iter() {
         for join in builder.callers().iter() {
            let parents = join.callers();
            if !parents
               .iter()
               .any(|parent| labelled.contains(&parent.start))
            {
               continue;
            }
            if parents.len() != 1 {
               return Err(format!(
                  "voice join at {:#x} has {} callers, refusing a shared target",
                  join.start,
                  parents.len()
               ));
            }
            check_arity(ix, join)?;
            joins.insert(join.start);
         }
      }
   }
   Ok(joins.into_iter().collect())
}

fn check_arity(ix: &Index<'_>, func: &Func<'_>) -> Found<()> {
   match stack_arity(ix, func) {
      Some(arity) if arity > MAX_JOIN_ARGS => {
         Err(format!(
            "voice join at {:#x} takes {arity} arguments, expected at most {MAX_JOIN_ARGS}",
            func.start
         ))
      },
      _ => Ok(()),
   }
}
