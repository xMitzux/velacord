use crate::{
   Found,
   index::{
      CodeMap,
      Reg,
      Step,
      flow,
   },
   locate::check_entry_for_hook,
   pick::Pick,
};

const PENDING_KEY: &str = "GUILD_JOIN_REQUEST_STATUS_TOOLTIP_PENDING";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Tooltip {
   pub render: usize,
   pub guild:  isize,
}

pub fn tooltip(ix: &CodeMap<'_>) -> Found<Tooltip> {
   let site = ix.text_uses(PENDING_KEY.as_bytes()).single(PENDING_KEY)?;
   let render = ix
      .function(site)
      .ok_or_else(|| format!("{PENDING_KEY} at {site:#x} belongs to no function"))?;
   render.callers().one("the tooltip's caller")?;

   let steps = render.plain_steps();
   let (mut at, mut fields) = (0, Vec::new());
   flow::follow(
      ix.isa,
      &steps,
      ix.isa.takes_after_slot(0)?,
      |step, holds_self| {
         at += 1;
         if let Some((reg, field)) = step.op.load()
            && field.size == 8
            && field.disp > 0
            && holds_self(field.base)
            && is_passed_on(ix, &steps[at..], reg)
         {
            fields.push(field.disp);
         }
      },
   );
   let guild = fields.into_iter().agreed("field the tooltip passes on")?;
   check_entry_for_hook(ix, render.start)?;
   Ok(Tooltip {
      render: render.start,
      guild,
   })
}

fn is_passed_on(ix: &CodeMap<'_>, steps: &[Step], value: Reg) -> bool {
   let mut passed = false;
   flow::follow(ix.isa, steps, value, |step, holds| {
      let as_argument = || (1..4).filter_map(|index| ix.isa.arg(index)).any(holds);
      passed |= flow::calls(step) && as_argument();
   });
   passed
}
