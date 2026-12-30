use std::sync::atomic::{
   AtomicU8,
   Ordering,
};

use phoenix_runtime::arguments::{
   Argument,
   ArgumentRule,
   Choice,
   Value,
};
use phoenix_sigs::locate::commands::{
   Bound,
   CommandChoices,
   OptionShape,
   WHOLE_CHOICE,
};

use super::suggestions;
use crate::{
   host::{
      Heap,
      Parts,
      WORD,
      glance_at_text,
      peek,
      put_word,
   },
   os,
};

pub const NOTHING: usize = usize::MAX;
const MOST: usize = 25;

pub struct Trust(AtomicU8);

impl Trust {
   const UNKNOWN: u8 = 0;
   const GOOD: u8 = 1;
   const BROKEN: u8 = 2;

   pub const fn unknown() -> Self {
      Self(AtomicU8::new(Self::UNKNOWN))
   }

   fn is(&self, state: u8) -> bool {
      self.0.load(Ordering::Acquire) == state
   }

   pub fn is_broken(&self) -> bool {
      self.is(Self::BROKEN)
   }

   pub fn check(&self, look: impl FnOnce() -> Option<bool>) -> bool {
      if self.is(Self::UNKNOWN) {
         match look() {
            Some(good) => self.learn(good),
            None => return false,
         }
      }
      self.is(Self::GOOD)
   }

   pub fn learn(&self, good: bool) {
      if good {
         let known = self.0.compare_exchange(
            Self::UNKNOWN,
            Self::GOOD,
            Ordering::AcqRel,
            Ordering::Acquire,
         );
         known.unwrap_or_else(|known| known);
      } else {
         self.0.store(Self::BROKEN, Ordering::Release);
      }
   }
}

pub fn newest(choices: &CommandChoices, list: usize) -> Option<usize> {
   let word = |at: usize| peek(at).map(|[word]| word);
   let list = if choices.list.indirect {
      word(list)?
   } else {
      list
   };
   let first = word(list.checked_add(choices.list.first_at)?)?;
   let count = word(list.checked_add(choices.list.len_at)?)?;
   let is_sound = first != 0 && first.is_multiple_of(WORD) && (1..=MOST).contains(&count);
   let before = count.checked_sub(1).filter(|_| is_sound)?;
   let size = choices.option.size;
   let newest = first.checked_add(before.checked_mul(size)?)?;
   os::copy_from_process(newest, size)
      .is_some()
      .then_some(newest)
}

pub fn offers_choices(choices: &CommandChoices, option: usize) -> bool {
   let Some([_, first, count]) = peek(option + choices.option.choices_at) else {
      return false;
   };
   let is_integer = |[tag]: [usize; 1]| tag as u64 == WHOLE_CHOICE;
   first != 0
      && (1..=suggestions::MOST).contains(&count)
      && peek(first + choices.choice.value_at).is_some_and(is_integer)
}

pub fn has_no_choices(choices: &CommandChoices, option: usize) -> bool {
   peek(option + choices.option.choices_at) == Some([0, WORD, 0])
}

pub unsafe fn limit(heap: Heap, layout: &OptionShape, option: *mut u8, parameter: &ArgumentRule) {
   let number = |limit: Option<f64>| limit.map(|limit| limit.to_ne_bytes().to_vec());
   let length = |limit: Option<u32>| limit.map(|limit| limit.to_ne_bytes().to_vec());
   for (bound, value) in [
      (&layout.value.min, number(parameter.floor_value)),
      (&layout.value.max, number(parameter.ceiling_value)),
      (&layout.length.min, length(parameter.min_chars)),
      (&layout.length.max, length(parameter.max_chars)),
   ] {
      if let Some(value) = value {
         unsafe { set_bound(bound, option, &value) };
      }
   }
   if parameter.channel_types.is_empty() {
      return;
   }
   unsafe {
      let list = option.add(layout.types_at);
      if Parts::at(list) == Parts::empty(align_of::<u16>())
         && let Some(types) = heap.copy(&parameter.channel_types)
      {
         types.write(list);
      }
   }
}

unsafe fn set_bound(bound: &Bound, option: *mut u8, value: &[u8]) {
   let some = 1_u64.to_ne_bytes();
   let some = &some[..some.len().min(bound.width.into())];
   unsafe {
      let tag = std::slice::from_raw_parts_mut(option.add(bound.at), some.len());
      if tag.iter().all(|&byte| byte == 0) {
         tag.copy_from_slice(some);
         value
            .as_ptr()
            .copy_to_nonoverlapping(option.add(bound.value_at()), value.len());
      }
   }
}

pub fn offered(command: &str, parameter: &ArgumentRule) -> Vec<Choice> {
   if !parameter.suggested {
      return parameter.choices.clone();
   }
   let mut offered = Vec::new();
   for suggestion in suggestions::list(command, &parameter.name) {
      let value = Value::Text(suggestion.value);
      offered.push(Choice {
         name: suggestion.label,
         value,
      });
   }
   offered
}

fn value(heap: Heap, layout: Option<&OptionShape>, value: &Value) -> Option<Parts> {
   let tagged = |tag: u64, bits: u64| {
      Some(Parts {
         cap: usize::try_from(tag).ok()?,
         ptr: usize::try_from(bits).ok()?,
         len: 0,
      })
   };
   match value {
      Value::Text(text) => heap.text(text),
      Value::Integer(number) => tagged(WHOLE_CHOICE, number.cast_unsigned()),
      Value::Number(number) => tagged(layout?.number_tag, number.to_bits()),
      _ => None,
   }
}

pub unsafe fn list(
   heap: Heap,
   choices: &CommandChoices,
   layout: Option<&OptionShape>,
   option: *mut u8,
   offered: &[Choice],
) {
   let offered = &offered[..offered.len().min(suggestions::MOST)];
   let place = unsafe { option.add(choices.option.choices_at) };
   let held = unsafe { Parts::at(place) };
   if offered.is_empty() || held.cap != 0 || held.len != 0 {
      return;
   }
   let size = choices.choice.size;
   let Some(block) = heap.block(offered.len() * size, WORD) else {
      return;
   };
   let mut listed = 0;
   for choice in offered {
      let Some(name) = heap.text(&choice.name) else {
         break;
      };
      let Some(value) = value(heap, layout, &choice.value) else {
         unsafe { heap.free_text(name) };
         break;
      };
      unsafe {
         let record = block.add(listed * size);
         record.write_bytes(0, size);
         name.write(record);
         value.write(record.add(choices.choice.value_at));
         put_word(record, 3 * WORD, NOTHING);
         put_word(record, 6 * WORD, NOTHING);
      }
      listed += 1;
   }
   let list = Parts {
      cap: offered.len(),
      ptr: block.expose_provenance(),
      len: listed,
   };
   unsafe { list.write(place) };
}

mod parsed {
   use super::WORD;

   pub const SIZE: usize = 6 * WORD;
   pub const VALUE: usize = 3 * WORD;
   pub const LETTERS_PER_NAME: usize = 32;
   pub const LONGEST_TEXT: usize = 4000;

   pub const INTEGER: usize = 1 << 63;
   pub const NUMBER: usize = INTEGER + 1;
   pub const BOOLEAN: usize = INTEGER + 2;
   pub const USER: usize = INTEGER + 3;
   pub const CHANNEL: usize = INTEGER + 4;
   pub const ROLE: usize = INTEGER + 5;
   pub const MENTIONABLE: usize = INTEGER + 6;
}

pub fn given(options: usize) -> Vec<Argument> {
   if options == 0 {
      return Vec::new();
   }
   match peek(options) {
      Some([_, first, count]) if first != 0 && count <= MOST => {
         let records = (0..count).map(|at| first + at * parsed::SIZE);
         records.filter_map(argument).collect()
      },
      _ => Vec::new(),
   }
}

fn argument(record: usize) -> Option<Argument> {
   let name = glance_at_text(record, parsed::LETTERS_PER_NAME)?;
   let place = record + parsed::VALUE;
   let [tag, held] = peek(place)?;
   let held = held as u64;
   let value = match tag {
      ..parsed::INTEGER => Value::Text(glance_at_text(place, parsed::LONGEST_TEXT)?),
      parsed::INTEGER => Value::Integer(held.cast_signed()),
      parsed::NUMBER => Value::Number(f64::from_bits(held)),
      parsed::BOOLEAN => Value::Boolean(held & 0xFF != 0),
      parsed::USER | parsed::MENTIONABLE => Value::User(held),
      parsed::CHANNEL => Value::Channel(held),
      parsed::ROLE => Value::Role(held),
      _ => return None,
   };
   Some(Argument { name, value })
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::arguments::KindOfValue;
   use phoenix_sigs::locate::commands::ListLayout;

   use super::{
      super::{
         layout::tests::{
            bounds,
            choices,
         },
         listing::tests::parameter,
      },
      *,
   };
   use crate::host::{
      nth_word,
      tests::{
         heap,
         open_bytes,
      },
   };

   const OPTION: usize = 0x128;

   fn address<T>(items: &[T]) -> usize {
      items.as_ptr().expose_provenance()
   }

   #[test]
   fn trust_is_lost_for_good() {
      let trust = Trust::unknown();
      assert!(!trust.check(|| None));
      assert!(!trust.is_broken());
      assert!(trust.check(|| Some(true)));
      assert!(trust.check(|| unreachable!()));
      trust.learn(false);
      assert!(trust.is_broken());
      trust.learn(true);
      assert!(trust.is_broken());
      assert!(!trust.check(|| Some(true)));
   }

   #[test]
   fn the_newest_option_is_the_last_one() {
      let choices = choices();
      let options = vec![0_usize; 2 * OPTION / WORD];
      let first = address(&options);
      let list = [0, 2, first];
      assert_eq!(newest(&choices, address(&list)), Some(first + OPTION));
      let pointer = [address(&list), 0, 0];
      let behind = CommandChoices {
         list: ListLayout {
            indirect: true,
            ..choices.list
         },
         ..choices.clone()
      };
      assert_eq!(newest(&behind, address(&pointer)), Some(first + OPTION));
      assert_eq!(newest(&choices, address(&pointer)), None);
      for broken in [[0, 0, first], [0, MOST + 1, first], [0, 1, first + 1], [
         0, 1, 0,
      ]] {
         assert_eq!(newest(&choices, address(&broken)), None);
      }
   }

   #[test]
   fn choices_are_recognised_by_their_layout() {
      let choices = choices();
      let mut option = vec![0_usize; OPTION / WORD];
      let at = choices.option.choices_at / WORD;
      option[at + 1] = WORD;
      assert!(has_no_choices(&choices, address(&option)));
      assert!(!offers_choices(&choices, address(&option)));
      let mut choice = vec![0_usize; choices.choice.size / WORD];
      choice[choices.choice.value_at / WORD] = 1 << 63;
      option[at..at + 3].copy_from_slice(&[1, address(&choice), 1]);
      assert!(offers_choices(&choices, address(&option)));
      assert!(!has_no_choices(&choices, address(&option)));
      choice[choices.choice.value_at / WORD] = 3;
      assert!(!offers_choices(&choices, address(&option)));
   }

   #[test]
   fn offered_choices_are_written_as_discord_keeps_them() {
      let choices = choices();
      let offer = |name: &str, value| {
         Choice {
            name: name.to_owned(),
            value,
         }
      };
      let offered = [
         offer("one", Value::Text("first".to_owned())),
         offer("two", Value::Integer(-2)),
         offer("half", Value::Number(0.5)),
         offer("no", Value::Boolean(true)),
         offer("never", Value::Integer(1)),
      ];
      let mut option = vec![0_usize; OPTION / WORD];
      option[choices.option.choices_at / WORD + 1] = WORD;
      let place = option.as_mut_ptr().cast::<u8>();
      unsafe {
         list(heap(), &choices, Some(&bounds()), place, &offered);
         let written = Parts::at(place.add(choices.option.choices_at));
         assert_eq!((written.cap, written.len), (5, 3));
         let record = |at: usize| written.start().add(at * choices.choice.size);
         let value = |at: usize| Parts::at(record(at).add(choices.choice.value_at));
         let named = |at: usize| glance_at_text(record(at).expose_provenance(), 32);
         assert_eq!(named(0).as_deref(), Some("one"));
         let text = record(0).add(choices.choice.value_at).expose_provenance();
         assert_eq!(glance_at_text(text, 32).as_deref(), Some("first"));
         assert_eq!(value(1).cap as u64, WHOLE_CHOICE);
         assert_eq!((value(1).ptr as u64).cast_signed(), -2);
         assert_eq!(value(2).cap as u64, bounds().number_tag);
         assert_eq!(value(2).ptr as u64, 0.5_f64.to_bits());
         assert_eq!(nth_word(record(1), 3 * WORD), NOTHING);
         assert_eq!(nth_word(record(1), 6 * WORD), NOTHING);
         list(heap(), &choices, None, place, &offered);
         assert_eq!(Parts::at(place.add(choices.option.choices_at)), written);
         heap().free_text(value(0));
         for at in 0..3 {
            heap().free_text(Parts::at(record(at)));
         }
         heap().free(written.start(), 5 * choices.choice.size, WORD);
      }
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn limits_only_fill_empty_places() {
      let layout = OptionShape {
         types_at: 0x40,
         ..bounds()
      };
      let mut option = vec![0_usize; 0x60 / WORD];
      option[9] = align_of::<u16>();
      option[2] = 1;
      option[3] = 77;
      let mut size = parameter("size", KindOfValue::Number);
      size.floor_value = Some(1.5);
      size.ceiling_value = Some(9.0);
      size.max_chars = Some(12);
      size.channel_types = vec![0, 5];
      let place = option.as_mut_ptr().cast::<u8>();
      unsafe { limit(heap(), &layout, place, &size) };
      assert_eq!(option[0], 1);
      assert_eq!(option[1] as u64, 1.5_f64.to_bits());
      assert_eq!(option[2..4], [1, 77]);
      assert_eq!(option[4], 0);
      assert_eq!(option[5] as u64, 1 | 12 << 32);
      let types = unsafe { Parts::at(place.add(0x40)) };
      assert_eq!((types.cap, types.len), (2, 2));
      unsafe {
         assert_eq!(types.start().cast::<[u16; 2]>().read(), [0, 5]);
         heap().free(types.start(), 4, 2);
      }
   }

   fn record(name: &'static str, value: [usize; 3]) -> [usize; 6] {
      let [a, b, c] = value;
      [name.len(), address(name.as_bytes()), name.len(), a, b, c]
   }

   #[test]
   fn given_options_become_arguments() {
      let text = "two words";
      let half = usize::try_from(1.5_f64.to_bits()).unwrap();
      let records = [
         record("note", [text.len(), address(text.as_bytes()), text.len()]),
         record("count", [parsed::INTEGER, (-3_isize).cast_unsigned(), 0]),
         record("ratio", [parsed::NUMBER, half, 0]),
         record("on", [parsed::BOOLEAN, 1, 0]),
         record("who", [parsed::USER, 42, 0]),
         record("whom", [parsed::MENTIONABLE, 43, 0]),
         record("where", [parsed::CHANNEL, 7, 0]),
         record("rank", [parsed::ROLE, 8, 0]),
         record("odd", [parsed::MENTIONABLE + 1, 0, 0]),
      ];
      let read = given(address(&[records.len(), address(&records), records.len()]));
      let expected = [
         ("note", Value::Text(text.to_owned())),
         ("count", Value::Integer(-3)),
         ("ratio", Value::Number(1.5)),
         ("on", Value::Boolean(true)),
         ("who", Value::User(42)),
         ("whom", Value::User(43)),
         ("where", Value::Channel(7)),
         ("rank", Value::Role(8)),
      ];
      let expected = expected.map(|(name, value)| {
         Argument {
            name: name.to_owned(),
            value,
         }
      });
      assert_eq!(read, expected);
   }

   #[test]
   fn broken_lists_give_no_arguments() {
      assert_eq!(given(0), []);
      for list in [[3, 16, 3], [99, 16, 99], [0, 0, 0]] {
         assert_eq!(given(address(&list)), []);
      }
   }
}
