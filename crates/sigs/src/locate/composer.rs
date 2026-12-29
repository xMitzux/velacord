use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
      LITERAL_REACH,
      Line,
      Place,
   },
   locate::CodePatch,
   pick::Pick,
};

const GIFT: &[u8] = b"gift-button.wrap";

pub fn composer_buttons(ix: &CodeMap<'_>) -> Found<usize> {
   Ok(ix.literal(GIFT).one("composer buttons")?.start)
}

pub fn composer_emoji(ix: &CodeMap<'_>, bar: usize) -> Found<Option<usize>> {
   let tooltips = ix.literal(b"emoji-tooltip");
   if tooltips.starts_with(bar) {
      return Ok(None);
   }
   let near_label = ix
      .text(b"CHAT_INPUT_BUTTON_INSERT_EMOJI")
      .into_iter()
      .flat_map(|label| ix.each_load(label.saturating_sub(LITERAL_REACH)..label + 1));
   let labelled = ix.funcs(near_label.map(|(site, _)| site));
   let button = tooltips.and(&labelled).one("composer emoji button")?;
   Ok(Some(button.start))
}

pub fn composer_gift(ix: &CodeMap<'_>) -> Found<CodePatch> {
   const BLOCK: usize = 128;
   const LEAD: usize = 0x20;
   let id = ix.text_uses(GIFT).single("gift button id")?;
   let func = ix
      .function(id)
      .ok_or_else(|| format!("the gift button id at {id:#x} belongs to no function"))?;
   let body = func.body();
   let named = body.find(id).ok_or("the gift button id did not decode")?;

   let filled = body
      .lines()
      .skip(named)
      .take(BLOCK)
      .filter_map(|line| word_set_to(&line, 1))
      .collect::<Vec<_>>();
   if filled.is_empty() {
      return Err("the gift button is never filled in".to_owned());
   }
   let left_out = |line: Line<'_>| {
      let cleared = ix.cleared(line.step).filter(|place| place.size == 8);
      let slot = word_set_to(&line, 0).or_else(|| line.on_stack(cleared?))?;
      filled.contains(&slot).then_some(line.step.at)
   };
   let empty = body.lines().filter_map(left_out).collect::<Vec<_>>();
   let branch = body.steps[..named]
      .iter()
      .find(|step| {
         let crate::index::Op::Fork(target) = step.op else {
            return false;
         };
         empty
            .iter()
            .any(|&at| step.at < at && (at.saturating_sub(LEAD)..=at).contains(&target))
      })
      .ok_or_else(|| format!("no branch leaves the gift button out at {empty:x?}"))?;

   let skip = CodePatch::always(ix, branch)?;
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Ok(skip);
   }
   match (branch.len, skip.shipped) {
      (6, [0x0F, 0x85, ..]) if skip.straddles() => test_never_zero(ix, branch.at),
      (6, [0x0F, 0x85, ..]) => Ok(skip),
      _ => {
         Err(format!(
            "the gift button branch at {:#x} is no near jne",
            branch.at
         ))
      },
   }
}

fn word_set_to(line: &Line<'_>, wanted: u64) -> Option<isize> {
   let (value, place) = line.op().store()?;
   let full = Place { size: 8, ..place };
   (place == full && line.number(value) == Some(wanted)).then(|| line.on_stack(place))?
}

fn test_never_zero(ix: &CodeMap<'_>, branch: usize) -> Found<CodePatch> {
   const TEST_ESP_ESP: [u8; 2] = [0x85, 0xE4];
   let test = branch - TEST_ESP_ESP.len();
   match ix.bytes(test) {
      Some([0x84, regs]) if regs >= 0xC0 => CodePatch::at(ix, test, &TEST_ESP_ESP),
      _ => {
         Err(format!(
            "the gift button branch at {branch:#x} crosses a word"
         ))
      },
   }
}
