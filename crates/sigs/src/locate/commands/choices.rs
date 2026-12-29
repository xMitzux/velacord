use super::{
   Callee,
   CommandCode,
   at_most,
   stored::factors,
   table::option,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      Place,
      RegSet,
      Step,
   },
   locate::serde_layout::struct_serializer,
   pick::Pick,
};

pub const CHOICE_INTEGER: u64 = 1 << 63;

const CHOICE_SIZE: usize = 0x60;
const SHIM: usize = 0x400;
const DEPTH: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListLayout {
   pub indirect: bool,
   pub len_at:   usize,
   pub first_at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OptionRecord {
   pub size:       usize,
   pub choices_at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChoiceRecord {
   pub size:     usize,
   pub value_at: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandChoices {
   pub pushes: Vec<Callee>,
   pub list:   ListLayout,
   pub option: OptionRecord,
   pub choice: ChoiceRecord,
}

pub fn command_choices(ix: &CodeMap<'_>, code: &CommandCode) -> Found<CommandChoices> {
   const LARGEST: usize = 0x4000;
   const DEEPEST: usize = 4;
   const WORD: usize = 8;
   let reached = ix
      .reached(code.convert.call.at, LARGEST, DEEPEST)
      .into_iter();
   let pushes = reached.filter_map(|func| Some((func, pushes_option(ix, &func)?)));
   let pushes = pushes.collect::<Vec<_>>();
   let acc_behind = pushes.iter().map(|&(_, behind)| behind);
   let acc_behind = acc_behind.agreed("list that built-in options are pushed to")?;
   let mut sizes = Vec::new();
   for (push, _) in &pushes {
      let own = factors(ix, push);
      let in_range = own
         .iter()
         .copied()
         .filter(|size| (0x100..0x400).contains(size));
      sizes.push(in_range.single("size of a built-in option")?);
      let callees = push.calls().into_iter().filter_map(|at| ix.function(at));
      let mut small = callees.filter(|callee| callee.size() <= LARGEST);
      let choice = CHOICE_SIZE as u64;
      if !own.contains(&choice) && !small.any(|callee| factors(ix, &callee).contains(&choice)) {
         return Err(format!(
            "{push:?} pushes an option without choices of {CHOICE_SIZE:#x} bytes"
         ));
      }
      at_most(ix, push.start, 2, "option push")?;
   }
   let option_size = sizes.into_iter().agreed("size of a built-in option")?;
   Ok(CommandChoices {
      pushes: pushes
         .iter()
         .map(|(push, _)| Callee::of(ix, push))
         .collect(),
      list:   ListLayout {
         indirect: acc_behind,
         len_at:   WORD,
         first_at: 2 * WORD,
      },
      option: OptionRecord {
         size:       usize::try_from(option_size).map_err(|err| format!("option size: {err}"))?,
         choices_at: 0x50,
      },
      choice: ChoiceRecord {
         size:     CHOICE_SIZE,
         value_at: 0x48,
      },
   })
}

fn pushes_option(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<bool> {
   const HEAD: usize = 64;
   let steps = func.flat_steps();
   let flags = steps.iter().filter_map(|step| step.op.load());
   let flags = flags.filter(|(_, from)| from.size == 1);
   let flags = flags.filter_map(|(_, from)| from.field()).settled();
   if ![option::NEEDED, option::TYPE]
      .iter()
      .all(|field| flags.contains(field))
   {
      return None;
   }
   let [mut list, mut pushed] = [RegSet::of(ix.isa.arg(0)?), RegSet::of(ix.isa.arg(1)?)];
   let mut behind = false;
   for step in func.head(HEAD) {
      if matches!(step.op, Op::Call(_) | Op::Jump(_) | Op::Fork(_) | Op::Ret) {
         return None;
      }
      if let Some((_, from)) = step.op.load() {
         if pushed.has(from.base) && from.size == 1 && from.field() == Some(option::TYPE) {
            return Some(behind);
         }
         behind |= list.has(from.base) && from == Place::word(from.base, 0);
      }
      list.pass(ix.isa, &step);
      pushed.pass(ix.isa, &step);
   }
   None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Span {
   pub min: Bound,
   pub max: Bound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OptionLayout {
   pub value:      Span,
   pub length:     Span,
   pub types_at:   usize,
   pub number_tag: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bound {
   pub at:    usize,
   pub width: u8,
}

impl Bound {
   #[must_use]
   pub fn value_at(self) -> usize {
      self.at + usize::from(self.width)
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
   Double,
   Unsigned,
}

impl Number {
   const fn size(self) -> u8 {
      match self {
         Self::Double => 8,
         Self::Unsigned => 4,
      }
   }

   fn read_by(self, ix: &CodeMap<'_>, step: &Step) -> Vec<Place> {
      if self == Self::Double {
         return double_read(ix, step).into_iter().collect();
      }
      let loads = step.op.loads().map(|(_, from)| from);
      loads.filter(|from| from.size == self.size()).collect()
   }
}

pub fn command_option_layout(ix: &CodeMap<'_>, choices: &CommandChoices) -> Found<OptionLayout> {
   let option = struct_serializer(ix, b"CommandOption", &[
      b"type",
      b"required",
      b"choices",
      b"autocomplete",
      b"channel_types",
      b"min_length",
      b"min_value",
      b"max_length",
      b"max_value",
   ])?;
   let choices_at = option.offset(b"choices")?;
   if choices_at != choices.option.choices_at {
      return Err(format!(
         "an option has its choices at {choices_at:#x} instead of {:#x}",
         choices.option.choices_at
      ));
   }
   let given = [(ix.isa.takes_after_slot(0)?, 0)];
   let body = Body::given(ix, option.func.flat_steps(), &given);
   let reads = body.lines().filter_map(|line| {
      let read = line.op().reads()?;
      Some((usize::try_from(line.in_given(read)?).ok()?, read.size))
   });
   let reads = reads.collect::<Vec<_>>();
   let bound = |name: &'static [u8], number: Number| {
      let label = String::from_utf8_lossy(name);
      let tag_at = option.offset(name)?;
      let tags = reads.iter().filter(|&&(at, _)| at == tag_at);
      let tag_size = tags
         .map(|&(_, size)| size)
         .agreed(&format!("size of {label}'s tag"))?;
      if tag_size != number.size() || !follows_tag(ix, option.writer(name)?, number) {
         return Err(format!(
            "{label} is no number behind a tag of {tag_size} bytes"
         ));
      }
      Ok(Bound {
         at:    tag_at,
         width: tag_size,
      })
   };
   Ok(OptionLayout {
      value:      Span {
         min: bound(b"min_value", Number::Double)?,
         max: bound(b"max_value", Number::Double)?,
      },
      length:     Span {
         min: bound(b"min_length", Number::Unsigned)?,
         max: bound(b"max_length", Number::Unsigned)?,
      },
      types_at:   option.offset(b"channel_types")?,
      number_tag: choice_number(ix, choices)?,
   })
}

fn follows_tag(ix: &CodeMap<'_>, serializer: usize, number: Number) -> bool {
   let behind = isize::from(number.size());
   let reached = ix.reached(serializer, SHIM, DEPTH);
   reached.iter().any(|func| {
      let steps = func.flat_steps();
      let mut tagged = RegSet::default();
      for step in &steps {
         let first = step.op.loads().next().map(|(_, from)| from);
         if let Some(tag) = first
            .or_else(|| step.op.reads())
            .filter(|tag| tag.disp == 0)
         {
            tagged.add(tag.base);
         }
      }
      tagged.remove(ix.isa.sp());
      let mut numbers = steps.iter().flat_map(|step| number.read_by(ix, step));
      numbers.any(|from| from.disp == behind && tagged.has(from.base))
   })
}

fn double_read(ix: &CodeMap<'_>, step: &Step) -> Option<Place> {
   if matches!(step.op, Op::VecLoad { size: 8, .. }) {
      return step.op.lanes().next().map(|lane| lane.place);
   }
   ix.sets_vector(step)?;
   ix.touches(step).first().map(|touch| touch.place)
}

fn choice_number(ix: &CodeMap<'_>, choices: &CommandChoices) -> Found<u64> {
   let choice = struct_serializer(ix, b"CommandChoice", &[b"name", b"value"])?;
   let value_at = choice.offset(b"value")?;
   if value_at != choices.choice.value_at {
      return Err(format!(
         "a choice has its value at {value_at:#x} instead of {:#x}",
         choices.choice.value_at
      ));
   }
   let serializers = ix.reached(choice.writer(b"value")?, SHIM, DEPTH);
   let highest = serializers.iter().filter_map(|func| highest_tag(ix, func));
   match highest.agreed("tags of a choice's value")? {
      1 => Ok(CHOICE_INTEGER + 1),
      highest => {
         Err(format!(
            "a choice's value has {} tags besides its text",
            highest + 1
         ))
      },
   }
}

fn highest_tag(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<u64> {
   const LARGEST: usize = 0x100;
   const MOST: u64 = 8;
   if func.size() > LARGEST {
      return None;
   }
   let steps = func.flat_steps();
   let mut words = steps.iter().filter_map(|step| step.op.loads_word());
   let (_, tag) = words.find(|(_, from)| from.disp == 0)?;
   let [value, len] = [tag.next(), tag.next().next()];
   let reads = |wanted: Place| {
      let mut loads = steps.iter().flat_map(|step| step.op.loads());
      loads.any(|(_, from)| from == wanted)
   };
   let mut doubles = steps.iter().filter_map(|step| double_read(ix, step));
   let is_double = doubles.any(|from| (from.base, from.disp) == (value.base, value.disp));
   if !is_double || !reads(value) || !reads(len) {
      return None;
   }
   let compared = steps.iter().filter_map(|step| {
      match step.op {
         Op::Cmp { value, .. } => Some(value),
         _ => None,
      }
   });
   compared.filter(|&value| value < MOST).max()
}
