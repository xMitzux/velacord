use crate::{
   Found,
   index::{
      Index,
      Op,
      flow::Val,
   },
   locate::{
      gpui_layout::handler_store,
      hosted::{
         Call,
         anchored_calls,
         empty_vec,
         extent,
         inlined,
         into_any,
         is_addr,
         slot_stores,
      },
      regs_of,
   },
};

const ANCHOR: &[u8] = b"report-radio";
const OPTION_ALIGN: u64 = 8;
const OPTION_DEPTH: usize = 3;
const OPTION_LEAST: usize = 0x30;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Radio {
   pub new:         usize,
   pub option_new:  usize,
   pub value:       usize,
   pub into_any:    usize,
   pub id_size:     usize,
   pub id:          IdLayout,
   pub options:     usize,
   pub option_size: usize,
   pub on_change:   usize,
   pub size:        usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct IdLayout {
   pub tag_at: usize,
   pub tag:    u8,
   pub key:    usize,
   pub name:   usize,
}

fn id_layout(ix: &Index<'_>, ctor: usize, size: usize) -> Found<IdLayout> {
   const NAME: usize = 24;
   let stores = slot_stores(ix, ctor)?;
   let at = |offset: isize| usize::try_from(offset).ok();
   let tags = stores
      .iter()
      .filter(|store| store.size == 1)
      .filter_map(|store| Some((at(store.offset)?, u8::try_from(store.value?).ok()?)))
      .collect::<Vec<_>>();
   let [(tag_at, tag)] = tags[..] else {
      return Err(format!("{ctor:#x} stores {} constant tag bytes", tags.len()));
   };
   let name = size
      .checked_sub(NAME)
      .ok_or_else(|| format!("{ctor:#x} builds a {size:#x}-byte ElementId"))?;
   let keys = stores
      .iter()
      .filter(|store| store.size == 8 && store.value.is_none())
      .filter_map(|store| at(store.offset))
      .filter(|&key| key % 8 == 0 && key + 8 <= name && !(key..key + 8).contains(&tag_at))
      .collect::<Vec<_>>();
   let [key] = keys[..] else {
      return Err(format!("{ctor:#x} stores {} keys before its name", keys.len()));
   };
   if tag_at >= name || !stores.iter().any(|store| at(store.offset).is_some_and(|o| o >= name)) {
      return Err(format!("{ctor:#x} writes no name at {name:#x}"));
   }
   Ok(IdLayout {
      tag_at,
      tag,
      key,
      name,
   })
}

pub fn radio(ix: &Index<'_>) -> Found<Option<Radio>> {
   let (page, hit, calls) = anchored_calls(ix, ANCHOR)?;
   if inlined(ix, &page, hit) {
      return Ok(None);
   }
   let (end, into_any) = into_any(ix, &calls)?;
   let calls = &calls[..end];
   let len = u64::try_from(ANCHOR.len()).map_err(|err| err.to_string())?;
   let id = calls
      .iter()
      .position(|call| is_addr(call.args[0], hit) && call.args[1] == Val::Imm(len))
      .ok_or_else(|| format!("{page:?} doesn't make the radio's ElementId"))?;
   let id_size = extent(ix, calls[id].callee, 8)?;
   let layout = id_layout(ix, calls[id].callee, id_size)?;
   let calls = &calls[id + 1..];

   let (new_at, options) = calls
      .iter()
      .enumerate()
      .find_map(|(at, call)| empty_vec(ix, call.callee, OPTION_ALIGN).ok().map(|vec| (at, vec)))
      .ok_or("RadioGroup::new not found")?;
   let (change_at, (on_change, size)) = calls
      .iter()
      .enumerate()
      .rev()
      .find_map(|(at, call)| handler_store(ix, call.callee).map(|found| (at, found)))
      .ok_or("RadioGroup::on_change not found")?;
   let [setter, value] = calls
      .get(new_at + 1..change_at)
      .ok_or("RadioGroup::on_change before new")?
   else {
      return Err(format!(
         "{} calls between RadioGroup::new and on_change",
         change_at.saturating_sub(new_at + 1)
      ));
   };
   let option_new = option_new(ix, setter.callee)?;
   let option_size = extent(ix, option_new, 8)?;
   if option_size < OPTION_LEAST {
      return Err(format!("{option_new:#x} builds a {option_size:#x}-byte RadioOption"));
   }
   if options + 24 > size || on_change + 16 > size {
      return Err(format!(
         "fields at {options:#x} and {on_change:#x} past a {size:#x}-byte RadioGroup"
      ));
   }
   Ok(Some(Radio {
      new: calls[new_at].callee,
      option_new,
      value: value.callee,
      into_any,
      id_size,
      id: layout,
      options,
      option_size,
      on_change,
      size,
   }))
}

fn option_new(ix: &Index<'_>, options: usize) -> Found<usize> {
   let mut level = vec![options];
   for _ in 0..OPTION_DEPTH {
      let calls = level
         .iter()
         .filter_map(|&func| ix.func(func).ok())
         .flat_map(|func| calls_in(ix, &func.flat_steps()))
         .collect::<Vec<_>>();
      if let Some(call) = calls.iter().find(|call| {
         matches!(
            (call.args[0], call.args[1]),
            (Val::Stack(value), Val::Stack(label)) if value != label
         )
      }) {
         return Ok(call.callee);
      }
      level.clear();
      for call in &calls {
         if !level.contains(&call.callee) {
            level.push(call.callee);
         }
      }
   }
   Err(format!("no RadioOption::new under {options:#x}"))
}

fn calls_in(ix: &Index<'_>, steps: &[crate::index::Step]) -> Vec<Call> {
   let regs = regs_of(ix, steps);
   steps
      .iter()
      .zip(&regs)
      .filter_map(|(step, regs)| {
         let Op::Call(callee) = step.op else {
            return None;
         };
         Some(Call {
            callee,
            args: std::array::from_fn(|at| {
               ix.isa
                  .slot_arg(at)
                  .map_or(Val::Unknown, |reg| regs[usize::from(reg)])
            }),
         })
      })
      .collect()
}
