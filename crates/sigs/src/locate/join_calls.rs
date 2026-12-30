use std::collections::HashSet;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

const JOIN_ALL: &[u8] = b"discord_desktop_voice::voice::op_runner::run<discord_desktop_voice::voice::op_runner::account_join_op_then<discord_desktop_voice::voice::joins::join_voice_channel_with";
const AWAIT_JOIN: [&[u8]; 2] = [
   b"discord_desktop_voice::voice::op_runner::account_op_async<discord_desktop_voice::voice::joins::join_voice_channel",
   b"discord_desktop_voice::voice::op_runner::account_op_async<discord_desktop_voice::voice::op_runner::account_op_then<discord_desktop_voice::voice::joins::join_voice_channel",
];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JoinCalls {
   pub joins:       Vec<usize>,
   pub channel_arg: usize,
}

pub fn join_calls(ix: &CodeMap<'_>) -> Found<JoinCalls> {
   const ARGUMENT_LIMIT: usize = 6;
   let labelled = ix.literal(b"join voice");
   if labelled.is_empty() {
      return Err("nothing is labelled \"join voice\"".to_owned());
   }
   let (mut joins, mut channel_arg) = (joins_that_run(ix, &labelled), 1);
   if joins.is_empty() {
      (joins, channel_arg) = (awaited_joins(ix, &labelled)?, 4);
   }
   if joins.is_empty() {
      return Err("nobody who says \"join voice\" gets to a join_voice_channel op".to_owned());
   }
   for join in &joins {
      if let Some(args) = arguments_on_stack(ix, join).filter(|&args| args > ARGUMENT_LIMIT) {
         return Err(format!(
            "voice join {join:?} takes {args} of {ARGUMENT_LIMIT} arguments"
         ));
      }
   }
   let joins = joins.into_iter().map(|join| join.start).settled();
   Ok(JoinCalls { joins, channel_arg })
}

fn joins_that_run<'ix>(ix: &'ix CodeMap<'ix>, labelled: &FuncList<'_>) -> Vec<Func<'ix>> {
   const HOPS: usize = 4;
   let (mut joins, mut seen) = (Vec::new(), HashSet::new());
   let mut ring = ix.literal(JOIN_ALL).into_iter().collect::<Vec<_>>();
   for _ in 0..HOPS {
      let (labelled, unlabelled) = ring
         .iter()
         .flat_map(Func::callers)
         .filter(|caller| seen.insert(caller.start))
         .partition::<Vec<_>, _>(|caller| labelled.starts_with(caller.start));
      joins.extend(labelled);
      ring = unlabelled;
   }
   joins
}

fn awaited_joins<'ix>(ix: &'ix CodeMap<'ix>, labelled: &FuncList<'_>) -> Found<Vec<Func<'ix>>> {
   let builders = AWAIT_JOIN
      .into_iter()
      .flat_map(|op| ix.literal(op).callers());
   let mut joins = Vec::new();
   for join in builders.flat_map(|builder| builder.callers()) {
      let parents = join.callers();
      if !parents
         .iter()
         .any(|parent| labelled.starts_with(parent.start))
      {
         continue;
      }
      if parents.len() > 1 {
         return Err(format!(
            "voice join {join:?} is shared by {} callers",
            parents.len()
         ));
      }
      joins.push(join);
   }
   Ok(joins)
}
