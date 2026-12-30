use super::{
   Callee,
   CommandCode,
   CommandTable,
   at_most,
   stored::{
      constants,
      factor,
      factors,
   },
   table::listing,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      RegSet,
      Step,
      compared,
   },
   pick::Pick,
};

const TAGS: std::ops::Range<u64> = 1..8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SectionRecord {
   pub size:        usize,
   pub app_id_at:   usize,
   pub name_at:     usize,
   pub commands_at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SectionTags {
   pub builtin: u64,
   pub app:     u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandSections {
   pub browse:         Callee,
   pub typed:          usize,
   pub bytes_per_item: usize,
   pub section:        SectionRecord,
   pub tag:            SectionTags,
}

pub fn command_sections(
   ix: &CodeMap<'_>,
   table: &CommandTable,
   code: &CommandCode,
) -> Found<CommandSections> {
   const ITEM_HEAD: usize = 0x20;
   const APP_ID_AT: usize = 8;
   const NAME_AT: usize = 0x10;
   const STRING: usize = 0x18;
   let label = label(ix, code.matcher.call.at)?;
   let labels = |steps: &[Step]| steps.iter().filter(|step| loads(step, label)).count();
   let is_labeled = |func: &Func<'_>| labels(&func.plain_steps()) > 0;
   let listing = listing(ix, table)?.start;
   let lists = [listing, code.collect.at];

   let browses = ix.funcs(ix.uses(label)).filter(|func| {
      let steps = func.plain_steps();
      let listed = steps.iter().filter_map(|step| step.op.callee());
      let listed = listed.filter(|callee| lists.contains(callee)).count();
      func.start != code.matcher.call.at && labels(&steps) == 2 && listed == 2
   });
   let browse = browses.one("list of all built-in commands")?;
   let steps = browse.plain_steps();
   let (builtin_tag, section_size) = section_of(ix, &steps, label)?;
   let app_kind = app_kind(&steps, builtin_tag)?;

   let item_size = code.command.size + ITEM_HEAD;
   let is_asked = |func: &Func<'_>| {
      let asks = func.callers().iter().copied().lone();
      asks.is_some_and(|asks| {
         ![code.matcher.call.at, browse.start].contains(&asks.start) && is_labeled(&asks)
      })
   };
   let sites = lists.into_iter().flat_map(|list| ix.call_sites(list));
   let typed = ix.funcs(sites).filter(|func| {
      func.start != listing
         && !is_labeled(func)
         && is_asked(func)
         && factors(ix, func).contains(&(item_size as u64))
         && reads_env_first(ix, func)
   });
   let typed = typed.one("list of typed built-in commands")?;
   at_most(ix, browse.start, 7, "list")?;
   at_most(ix, typed.start, 1, "typed list")?;
   Ok(CommandSections {
      browse:         Callee::of(ix, &browse),
      typed:          typed.start,
      bytes_per_item: item_size,
      section:        SectionRecord {
         size:        section_size,
         app_id_at:   APP_ID_AT,
         name_at:     NAME_AT,
         commands_at: NAME_AT + STRING,
      },
      tag:            SectionTags {
         builtin: builtin_tag,
         app:     app_kind,
      },
   })
}

fn loads(step: &Step, wanted: usize) -> bool {
   let address = step.op.address();
   address.is_some_and(|(_, target)| target == wanted)
}

fn label(ix: &CodeMap<'_>, matcher: usize) -> Found<usize> {
   const KEY: &[u8] = b"COMMAND_SECTION_BUILT_IN_NAME";
   let texts = ix.text(KEY).into_iter();
   let strs = texts.flat_map(|text| ix.words_above(text).filter(move |slot| slot.ptr == text));
   let slots = strs
      .filter(|slot| slot.len == KEY.len())
      .map(|slot| slot.slot);
   slots
      .filter(|&slot| ix.funcs(ix.uses(slot)).starts_with(matcher))
      .single("name of the built-in section")
}

fn reads_env_first(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const ARGS: usize = 4;
   let mut given = RegSet::default();
   for arg in (0..ARGS).filter_map(|index| ix.isa.arg(index)) {
      given.add(arg);
   }
   for step in func.plain_steps() {
      let read = step.op.loads().next().map(|(_, from)| from.base);
      if let Some(read) = read.filter(|&read| given.has(read)) {
         return ix.isa.arg(0) == Some(read);
      }
      given.lose(ix.isa, &step);
   }
   false
}

fn app_kind(browse: &[Step], builtin_tag: u64) -> Found<u64> {
   const NEAR: usize = 2;
   let tags = browse.iter().enumerate().filter_map(|(at, step)| {
      if let Some((place, tag)) = step.op.compares() {
         return matches!(place.size, 4 | 8).then_some(tag);
      }
      let (tag, _) = step
         .op
         .load()
         .filter(|(_, from)| matches!(from.size, 4 | 8))?;
      compared(browse[at + 1..].iter().take(NEAR), tag)
   });
   tags
      .filter(|tag| TAGS.contains(tag) && *tag != builtin_tag)
      .agreed("tag of an app's section")
}

fn section_of(ix: &CodeMap<'_>, browse: &[Step], label: usize) -> Found<(u64, usize)> {
   const SMALLEST: u64 = 0x40;
   let labeled = browse.iter().rposition(|step| loads(step, label));
   let behind = &browse[labeled.ok_or("the list names no section")?..];
   let mut stored = constants(ix, behind).into_iter();
   let tag = stored
      .find(|stored| TAGS.contains(&stored.value))
      .ok_or("the list stores no tag for its section")?;
   let mut sizes = behind[tag.at..].iter().filter_map(|step| factor(ix, step));
   let size = sizes
      .find(|&size| size >= SMALLEST)
      .ok_or("the list adds no section")?;
   let size = usize::try_from(size).map_err(|err| format!("size of a section: {err}"))?;
   Ok((tag.value, size))
}
