use crate::{
   Found,
   index::{
      Index,
      Op,
      flow,
   },
   one,
};

const JOIN_PENDING: &[u8] = b"GUILD_JOIN_REQUEST_STATUS_TOOLTIP_PENDING";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Tooltip {
   pub render: usize,
   pub guild:  isize,
}

pub fn tooltip(ix: &Index<'_>) -> Found<Tooltip> {
   let render = ix.func(loader(ix, JOIN_PENDING)?)?;
   render.callers().one("the tooltip render's caller")?;
   let this = ix.isa.slot_arg(0).ok_or("no register for self")?;
   let steps = render.flat_steps();
   let (mut seen, mut loads) = (0, Vec::new());
   flow::follow(ix.isa, &steps, this, |step, holds| {
      seen += 1;
      if let Op::Load {
         reg,
         base,
         offset: offset @ 1..,
         size: 8,
      } = step.op
         && holds(base)
      {
         loads.push((seen, reg, offset));
      }
   });
   let mut passed = loads
      .into_iter()
      .filter(|&(after, id, _)| {
         let mut reaches = false;
         flow::follow(ix.isa, &steps[after..], id, |step, holds| {
            reaches |=
               flow::calls(step) && (1..4).any(|index| ix.isa.arg(index).is_some_and(holds));
         });
         reaches
      })
      .map(|(.., offset)| offset)
      .collect::<Vec<_>>();
   passed.sort_unstable();
   passed.dedup();
   let [guild] = passed[..] else {
      return Err(format!(
         "{:#x} passes fields {passed:#x?} of self to calls",
         render.start
      ));
   };
   crate::locate::entry_hookable(ix, render.start)?;
   Ok(Tooltip {
      render: render.start,
      guild,
   })
}

fn loader(ix: &Index<'_>, key: &[u8]) -> Found<usize> {
   let name = String::from_utf8_lossy(key);
   let loads = ix
      .text(key)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   let load = one(&format!("{name} load"), &loads)?;
   ix.function(load)
      .map(|func| func.start)
      .ok_or_else(|| format!("the {name} load at {load:#x} is in no function"))
}
