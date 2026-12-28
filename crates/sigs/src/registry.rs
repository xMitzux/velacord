use std::{
   collections::{
      BTreeMap,
      BTreeSet,
      HashMap,
   },
   iter,
};

use phoenix_hook::image::Image;

use crate::{
   Found,
   index::{
      Isa,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
      op,
   },
   pick::Pick,
};

const MESSAGES: &str = "MESSAGE_CREATE";
const EDITS: &str = "MESSAGE_UPDATE";
const SESSIONS: &str = "READY_SUPPLEMENTAL";

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("no gateway table holds {seed}")]
   NotFound { seed: &'static str },
   #[error("{} gateway tables hold {seed}", .slots.len())]
   Ambiguous {
      seed:  &'static str,
      slots: Vec<usize>,
   },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventId(usize);

impl EventId {
   #[must_use]
   pub const fn index(self) -> usize {
      self.0
   }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GatewayEntry {
   pub name:    String,
   pub slots:   Vec<usize>,
   pub handler: usize,
}

#[derive(Default)]
pub struct GatewayRegistry {
   entries: Vec<GatewayEntry>,
   by_name: HashMap<String, EventId>,
}

impl GatewayRegistry {
   pub fn locate(image: &Image<'_>) -> Result<Self, Error> {
      let tables = Tables {
         image,
         word: image.pointer_width,
      };
      let mut entries = tables.messages()?;
      match tables.sessions() {
         Ok(found) => {
            for table in found {
               merge(&mut entries, table);
            }
         },
         Err(Error::NotFound { .. }) => {},
         Err(err) => return Err(err),
      }
      let lists_edits = entries.iter().any(|entry| entry.name == EDITS);
      for table in tables.edits() {
         if !lists_edits {
            entries.retain(|known| {
               let mut same = table.iter().filter(|entry| entry.name == known.name);
               same.all(|entry| entry.handler == known.handler)
            });
         }
         merge(&mut entries, table);
      }
      Ok(Self::from_entries(entries))
   }

   #[must_use]
   pub fn from_entries(entries: Vec<GatewayEntry>) -> Self {
      let ids = (0..).map(EventId);
      let names = entries.iter().map(|entry| entry.name.clone());
      Self {
         by_name: names.zip(ids).collect(),
         entries,
      }
   }

   #[must_use]
   pub fn entries(&self) -> &[GatewayEntry] {
      &self.entries
   }

   #[must_use]
   pub fn id(&self, name: &str) -> Option<EventId> {
      self.by_name.get(name).copied()
   }

   #[must_use]
   pub fn entry(&self, id: EventId) -> &GatewayEntry {
      &self.entries[id.index()]
   }

   pub fn iter(&self) -> impl Iterator<Item = (EventId, &GatewayEntry)> {
      (0..).map(EventId).zip(&self.entries)
   }

   pub fn ok_word(&self, image: &Image<'_>, isa: Isa) -> Found<u64> {
      let mode = usize::from(isa == Isa::Thumb2);
      let handlers = self.entries.iter().map(|entry| entry.handler & !mode);
      let handlers = handlers.collect::<BTreeSet<_>>();
      let functions = image.functions();
      let mut votes = BTreeMap::<u64, usize>::new();
      for &handler in &handlers {
         let behind = functions.partition_point(|&(start, _)| start <= handler);
         let steps = match functions[..behind].last() {
            Some(&(start, end)) if start == handler => op::decode(image, isa, start, end),
            Some(&(_, end)) if handler < end => continue,
            _ => {
               let listed = functions.get(behind).map(|&(start, _)| start);
               let other = handlers.range(handler + 1..).next().copied();
               unlisted(image, isa, handler, listed.into_iter().chain(other).min())
            },
         };
         if let Some(word) = Results::of(isa, &steps).into_iter().lone() {
            *votes.entry(word).or_default() += 1;
         }
      }
      let votes = votes.into_iter().map(|(word, count)| (count, word));
      votes.ahead("the result of a gateway handler", 2)
   }
}

fn merge(into: &mut Vec<GatewayEntry>, table: Vec<GatewayEntry>) {
   for entry in table {
      let Some(known) = into.iter_mut().find(|known| known.name == entry.name) else {
         into.push(entry);
         continue;
      };
      if known.handler == entry.handler {
         for slot in entry.slots {
            if !known.slots.contains(&slot) {
               known.slots.push(slot);
            }
         }
      }
   }
}

fn first_of_run(from: usize, stride: usize, holds: impl Fn(usize) -> bool) -> usize {
   let before = |at: &usize| at.checked_sub(stride).filter(|&at| holds(at));
   iter::successors(Some(from), before).last().unwrap_or(from)
}

#[derive(Clone, Copy)]
enum Domain {
   Numbered,
   Plain,
}

struct Tables<'img> {
   image: &'img Image<'img>,
   word:  usize,
}

impl Tables<'_> {
   const fn entry_size(&self) -> usize {
      3 * self.word
   }

   fn pair(&self, at: usize) -> Option<(usize, usize)> {
      let first = self.image.read_usize(at)?;
      Some((first, self.image.read_usize(at + self.word)?))
   }

   fn name(&self, at: usize, is_letter: impl Fn(&u8) -> bool) -> Option<String> {
      const LONGEST: usize = 64;
      let (text, len) = self.pair(at)?;
      if !(1..=LONGEST).contains(&len) {
         return None;
      }
      let name = self.image.read(text, len)?;
      let mut letters = name.iter();
      let is_name = letters.all(|byte| is_letter(byte) || matches!(byte, b'0'..=b'9' | b'_'));
      is_name.then(|| String::from_utf8(name.to_vec()).ok())?
   }

   fn handler(&self, slot: usize) -> Option<usize> {
      let handler = self.image.read_usize(slot + 2 * self.word)?;
      self.image.is_function(handler).then_some(handler)
   }

   fn entry(&self, slot: usize) -> Option<GatewayEntry> {
      Some(GatewayEntry {
         name:    self.name(slot, u8::is_ascii_uppercase)?,
         slots:   vec![slot],
         handler: self.handler(slot)?,
      })
   }

   fn first_entry(&self, slot: usize) -> usize {
      first_of_run(slot, self.entry_size(), |slot| self.entry(slot).is_some())
   }

   fn table(&self, slot: usize) -> Vec<GatewayEntry> {
      let slots = (self.first_entry(slot)..).step_by(self.entry_size());
      slots.map_while(|slot| self.entry(slot)).collect()
   }

   fn naming(&self, event: &'static str) -> impl Iterator<Item = BTreeSet<usize>> {
      let texts = self.image.find_bytes_iter(event.as_bytes());
      texts.map(|text| {
         let slots = self.image.pointers_to(text).into_iter();
         let slots = slots.filter(|&slot| {
            self.image.read_usize(slot + self.word) == Some(event.len())
               && self.handler(slot).is_some()
         });
         slots.collect()
      })
   }

   fn messages(&self) -> Result<Vec<GatewayEntry>, Error> {
      let slots = self.naming(MESSAGES).find(|slots| !slots.is_empty());
      let slots = slots.ok_or(Error::NotFound { seed: MESSAGES })?;
      let domains = slots.iter().map(|&slot| {
         let first = self.first_entry(slot);
         self.domains_with(first, Domain::Numbered)
      });
      if let Some(domains) = domains.collect::<Option<Vec<_>>>() {
         let mut entries = Vec::new();
         for table in domains {
            merge(&mut entries, table);
         }
         return Ok(entries);
      }
      match Vec::from_iter(slots)[..] {
         [slot] => Ok(self.table(slot)),
         ref slots => {
            Err(Error::Ambiguous {
               seed:  MESSAGES,
               slots: slots.to_vec(),
            })
         },
      }
   }

   fn sessions(&self) -> Result<Vec<Vec<GatewayEntry>>, Error> {
      let tables = self.naming(SESSIONS).map(|slots| {
         let tables = slots.into_iter().map(|slot| (slot, self.table(slot)));
         tables
            .filter(|(_, table)| table.len() > 1)
            .collect::<Vec<_>>()
      });
      let mut tables = tables.filter(|tables| !tables.is_empty());
      let mut tables = tables.next().unwrap_or_default().into_iter();
      let Some((slot, table)) = tables.next() else {
         return Err(Error::NotFound { seed: SESSIONS });
      };
      if !tables.as_slice().is_empty() {
         let others = tables.map(|(slot, _)| slot);
         return Err(Error::Ambiguous {
            seed:  SESSIONS,
            slots: iter::once(slot).chain(others).collect(),
         });
      }
      let whole = self.session_domains(&table);
      Ok(iter::once(table).chain(whole).collect())
   }

   fn session_domains(&self, table: &[GatewayEntry]) -> Option<Vec<GatewayEntry>> {
      let slot_of = |entry: &GatewayEntry| entry.slots.first().copied();
      let seed = slot_of(table.iter().find(|entry| entry.name == SESSIONS)?)?;
      let slots = table.iter().filter_map(slot_of);
      let slots = slots.filter(|&slot| slot <= seed);
      let mut domains = slots.filter_map(|slot| self.domains_with(slot, Domain::Plain));
      domains.find(|domains| {
         let mut entries = domains.iter();
         entries.any(|entry| entry.name == SESSIONS && entry.slots.contains(&seed))
      })
   }

   fn edits(&self) -> impl Iterator<Item = Vec<GatewayEntry>> {
      let slots = self.naming(EDITS).flatten().collect::<BTreeSet<_>>();
      slots.into_iter().map(|slot| self.table(slot))
   }

   const fn list_at(&self, domain: Domain) -> usize {
      match domain {
         Domain::Numbered => 3 * self.word,
         Domain::Plain => 2 * self.word,
      }
   }

   fn domain(&self, at: usize, domain: Domain) -> Option<Vec<GatewayEntry>> {
      const LARGEST_NUMBER: usize = 1024;
      const MOST_ENTRIES: usize = 256;
      self.name(at, u8::is_ascii_lowercase)?;
      if matches!(domain, Domain::Numbered)
         && self.image.read_usize(at + 2 * self.word)? > LARGEST_NUMBER
      {
         return None;
      }
      let (list, len) = self.pair(at + self.list_at(domain))?;
      if len > MOST_ENTRIES || !list.is_multiple_of(self.word) {
         return None;
      }
      let entries = (0..len).map(|index| self.entry(list + index * self.entry_size()));
      entries.collect()
   }

   fn domains_with(&self, list: usize, kind: Domain) -> Option<Vec<GatewayEntry>> {
      let list_at = self.list_at(kind);
      let size = list_at + 2 * self.word;
      let is_domain = |at: usize| self.domain(at, kind).is_some();
      let naming = self.image.pointers_to(list).into_iter();
      let holding = naming.filter_map(|slot| slot.checked_sub(list_at));
      let holding = holding.filter(|&at| is_domain(at));
      let firsts = holding.map(|at| first_of_run(at, size, is_domain));
      let mut entries = Vec::new();
      let firsts = firsts.collect::<BTreeSet<_>>();
      for first in firsts {
         let domains = (first..).step_by(size);
         let domains = domains.map_while(|at| self.domain(at, kind));
         let domains = domains.collect::<Vec<_>>();
         if domains.len() > 1 {
            let mut table = Vec::new();
            for domain in domains {
               merge(&mut table, domain);
            }
            merge(&mut entries, table);
         }
      }
      (!entries.is_empty()).then_some(entries)
   }
}

fn unlisted(image: &Image<'_>, isa: Isa, start: usize, next: Option<usize>) -> Vec<Step> {
   const LONGEST: usize = 64 * 1024;
   let longest = start.saturating_add(LONGEST);
   let end = next.map_or(longest, |next| next.min(longest));
   let mut steps = op::decode(image, isa, start, end);
   let last = steps.last().map_or(0, |step| step.at);
   let mut reached = 0;
   let end = steps.iter().position(|step| {
      let leaves = match step.op {
         Op::Ret => true,
         Op::Jump(target) => target <= step.at || last < target,
         _ => false,
      };
      if let Op::Branch(target) | Op::Jump(target) = step.op
         && !leaves
      {
         reached = reached.max(target);
      }
      leaves && reached <= step.at
   });
   if let Some(end) = end {
      steps.truncate(end + 1);
   }
   steps
}

struct Results {
   isa:     Isa,
   result:  RegSet,
   spills:  Vec<(Reg, isize)>,
   numbers: [Option<u64>; 32],
   words:   BTreeSet<u64>,
}

impl Results {
   fn of(isa: Isa, steps: &[Step]) -> BTreeSet<u64> {
      let mut results = Self {
         isa,
         result: RegSet::of(isa.sret()),
         spills: Vec::new(),
         numbers: [None; 32],
         words: BTreeSet::new(),
      };
      for step in steps {
         results.pass(step);
      }
      results.words
   }

   fn forget(&mut self, lost: u32) {
      self.result.forget(lost);
      for (reg, number) in self.numbers.iter_mut().enumerate() {
         if lost >> reg & 1 == 1 {
            *number = None;
         }
      }
   }

   const fn number(&self, value: Value) -> Option<u64> {
      match value {
         Value::Imm(number) => Some(number),
         Value::Reg(reg) => self.numbers[reg as usize],
      }
   }

   fn pass(&mut self, step: &Step) {
      let sp = self.isa.sp();
      self.forget(step.writes);
      self
         .spills
         .retain(|&(base, _)| base == sp || !step.sets(base));
      match step.op {
         Op::Call(_) => self.forget(self.isa.caller_saved()),
         Op::Offset { reg, .. } => self.forget(1 << reg),
         Op::Imm { reg, value } => {
            self.forget(1 << reg);
            self.numbers[usize::from(reg)] = Some(value);
         },
         Op::Move { dst, src } => {
            let (is_result, number) = (self.result.has(src), self.number(Value::Reg(src)));
            self.forget(1 << dst);
            self.numbers[usize::from(dst)] = number;
            if is_result {
               self.result.add(dst);
            }
         },
         Op::Load {
            reg,
            base,
            offset,
            size,
         } => {
            self.forget(1 << reg);
            if self.is_word(size) && self.spills.contains(&(base, offset)) {
               self.result.add(reg);
            }
         },
         Op::LoadPair {
            regs: [first, second],
            ..
         } => self.forget(1 << first | 1 << second),
         Op::Store {
            value,
            base,
            offset,
            size,
         } if self.is_word(size) => {
            if self.result.has(base) {
               self.answer(value, offset);
            } else if let Value::Reg(reg) = value {
               self.spills.retain(|&spill| spill != (base, offset));
               if self.result.has(reg) {
                  self.spills.push((base, offset));
               }
            }
         },
         Op::StorePair {
            values: [first, _],
            base,
            offset,
            size,
         } if self.is_word(size) && self.result.has(base) => {
            self.answer(Value::Reg(first), offset);
         },
         _ => {},
      }
   }

   fn is_word(&self, size: u8) -> bool {
      isize::from(size) == self.isa.word()
   }

   fn answer(&mut self, value: Value, offset: isize) {
      if offset == 0 {
         self.words.extend(self.number(value));
      }
   }
}
