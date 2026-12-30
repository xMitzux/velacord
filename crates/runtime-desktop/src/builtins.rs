mod layout;
mod listing;
mod options;
mod run;
mod section;
mod suggestions;

use std::{
   cell::Cell,
   mem::MaybeUninit,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   locate::commands::{
      Callee,
      Clear,
      CommandChoices,
      CommandCode,
      CommandSections,
      CommandTable,
      LOOKUP_ARGS,
      LOOKUP_EXTRA_ARGS,
      OptionShape,
      entry,
      option,
   },
};

use self::{
   listing::{
      CatalogPlugin,
      Listing,
      suggested,
   },
   options::Trust,
   section::Sections,
};
use crate::{
   detour::{
      Original,
      function_at,
      guarded,
      with_result_place,
   },
   host::{
      Heap,
      Parts,
      WORD,
      glance_at_text,
      peek,
      put_word,
      words_at,
   },
   located::{
      self,
      LazyMap,
   },
};

type Word = MaybeUninit<usize>;
type CollectCall = unsafe extern "C" fn(*mut u8, *mut [usize; 2]) -> *mut u8;
type ConvertCall = unsafe extern "C" fn(*mut u8, Word, Word, Word, Word, Word) -> *mut u8;
type LookupCall =
   unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, Word) -> *mut u8;
type LookupExtraCall =
   unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, u8, Word, Word) -> *mut u8;
type SendCommandCall = unsafe extern "C" fn(*mut u8, Word, u64, *const u8, usize, Word) -> *mut u8;
type RunCommandCall =
   unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, *mut u8) -> *mut u8;
type PickRunnerCall = unsafe extern "C" fn(Word, Word, *const u8, usize, Word, Word) -> Word;
type ClearInputCall = unsafe extern "C" fn(Word, Word, Word) -> Word;
type HandlersCall = unsafe extern "C" fn(*mut usize, usize) -> Word;
type NameEntry = unsafe fn(*const u8) -> Slice;
type TypedCall = unsafe fn(*mut u8) -> Slice;
type BrowseCall = unsafe extern "C" fn(*mut u8, Word, Word, Word, Word, Word, Word) -> *mut u8;
type UsedCall = unsafe extern "C" fn(Word, Word, *const u8, *const u8, usize, Word);
type PushCall = unsafe extern "C" fn(*mut u8, *const u8) -> Word;

const _: () = assert!(LOOKUP_ARGS == 7 && LOOKUP_EXTRA_ARGS == 9);

#[repr(C)]
#[derive(Clone, Copy)]
struct Slice {
   start: *const u8,
   len:   usize,
}

const ID: &str = "-velacord-";
const LONGEST_ID: usize = 32;
const MOST_LISTED: usize = 256;

static COLLECT: Original<CollectCall> = Original::new();
static MATCHER: Original<LookupCall> = Original::new();
static MATCHER_EXTRA: Original<LookupExtraCall> = Original::new();
static BY_ID: Original<LookupCall> = Original::new();
static SUBMIT: Original<SendCommandCall> = Original::new();
static EXECUTE: Original<RunCommandCall> = Original::new();
static RUNNER: Original<PickRunnerCall> = Original::new();
static NAME: Original<NameEntry> = Original::new();
static TYPED: Original<TypedCall> = Original::new();
static BROWSE: Original<BrowseCall> = Original::new();
static USED: Original<UsedCall> = Original::new();
static PUSH: [Original<PushCall>; 2] = [const { Original::new() }; 2];

static SETUP: OnceLock<Setup> = OnceLock::new();
static IDS: Trust = Trust::unknown();
static CHOICES: Trust = Trust::unknown();

thread_local! {
   static CLEAR: Cell<bool> = const { Cell::new(false) };
}

struct Setup {
   table:      CommandTable,
   code:       CommandCode,
   choices:    Option<CommandChoices>,
   layout:     Option<OptionShape>,
   sections:   Option<CommandSections>,
   convert:    ConvertCall,
   clear:      ClearDraft,
   tag_for_ok: Option<usize>,
   shrug:      String,
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match start(image, ix) {
      Ok(setup) => {
         SETUP.get_or_init(|| setup);
      },
      Err(why) => log::warn!("commands: {why}, so Discord's list stays without plugins"),
   }
}

fn start(image: &Image<'static>, ix: &LazyMap<'_>) -> Found<Setup> {
   let table = located::BUILTIN_TABLE.get(ix)?;
   let code = located::BUILTIN_CODE.get(ix)?;
   let submit = located::SUBMIT.get(ix)?;
   let run = located::BUILTIN_RUN.get(ix)?;
   let lookup = located::BUILTIN_LOOKUP.get(ix)?;
   let analytics = located::BUILTIN_ANALYTICS.get(ix)?;
   let choices = or_without(located::BUILTIN_CHOICES.get(ix), "they list no suggestions");
   let layout = or_without(
      located::BUILTIN_OPTIONS.get(ix),
      "options can't carry limits or channel types",
   );
   let sections = or_without(located::BUILTIN_SECTIONS.get(ix), "they list as Built-In");
   layout::check(&table, &code, &run, layout.as_ref(), choices.as_ref())?;
   let convert = function_at(callable(code.convert.call)?);
   let clear = ClearDraft::new(run.clear)?;
   let tag_for_ok = run.result.tag_for_ok.map(usize::try_from).transpose();
   let tag_for_ok = tag_for_ok.map_err(|err| err.to_string())?;
   let at = |func| {
      Callee {
         at:     func,
         out_x8: false,
      }
   };
   let hooked = unsafe {
      hook(image, &COLLECT, code.collect, collect, "collect")
         && if code.matcher.extra_args {
            hook(
               image,
               &MATCHER_EXTRA,
               code.matcher.call,
               matcher_extra,
               "matcher",
            )
         } else {
            hook(image, &MATCHER, code.matcher.call, matcher, "matcher")
         }
         && hook(image, &BY_ID, code.by_id, by_id, "id")
         && hook(image, &SUBMIT, submit, submitted, "submit")
         && hook(image, &EXECUTE, run.execute, execute, "execute")
         && hook(image, &RUNNER, run.runner, runner, "runner")
         && hook(image, &NAME, at(lookup.name), name, "name")
         && hook(image, &USED, analytics, used, "analytics")
   };
   if !hooked {
      return Err("part of it couldn't be followed".to_owned());
   }
   let choices = choices.filter(|choices| unsafe {
      match choices.pushes[..] {
         [one] => hook(image, &PUSH[0], one, push::<0>, "option"),
         [one, two] => {
            hook(image, &PUSH[0], one, push::<0>, "option")
               && hook(image, &PUSH[1], two, push::<1>, "second option")
         },
         _ => false,
      }
   });
   let sections = sections.filter(|sections| unsafe {
      hook(image, &BROWSE, sections.browse, browse, "section")
         && hook(image, &TYPED, at(sections.typed), typed, "section name")
   });
   log::info!(
      "commands: list at {:#x}, start at {:#x}, {} suggestions, {} section",
      code.collect.at,
      run.execute.at,
      if choices.is_some() { "with" } else { "without" },
      if sections.is_some() {
         "in their own"
      } else {
         "in Discord's"
      },
   );
   let kind = table.shrug + table.field.key_at + entry::FLAGS * WORD + entry::KIND;
   let kind = unsafe { ptr::with_exposed_provenance::<u8>(kind).read() };
   Ok(Setup {
      table,
      code,
      choices,
      layout,
      sections,
      convert,
      clear,
      tag_for_ok,
      shrug: format!("-{kind}"),
   })
}

fn or_without<T>(found: Found<T>, then: &str) -> Option<T> {
   found
      .inspect_err(|err| log::warn!("trouble with the built-in commands: {err}, so {then}"))
      .ok()
}

fn callable(callee: Callee) -> Found<usize> {
   if callee.out_x8 {
      return Ok(with_result_place(callee.at)?);
   }
   Ok(callee.at)
}

unsafe fn hook<F: Copy>(
   image: &Image<'static>,
   original: &Original<F>,
   callee: Callee,
   detour: F,
   what: &str,
) -> bool {
   let what = format!("commands: can't follow {what}");
   unsafe {
      if callee.out_x8 {
         original.at_builder(image, callee.at, detour, &what)
      } else {
         original.at_entry(image, callee.at, detour, &what)
      }
   }
}

#[derive(Clone, Copy)]
enum ClearDraft {
   Direct(ClearInputCall),
   Handler {
      handlers: HandlersCall,
      set_at:   usize,
      call_at:  usize,
   },
}

impl ClearDraft {
   const HANDLERS: usize = 64;

   fn new(clear: Clear) -> Found<Self> {
      let (get, set_at, call_at) = match clear {
         Clear::Direct(func) => return Ok(Self::Direct(function_at(func))),
         Clear::Handler {
            get,
            set_at,
            call_at,
         } => (get, set_at, call_at),
      };
      if [set_at, call_at]
         .iter()
         .any(|at| !at.is_multiple_of(WORD) || at / WORD >= Self::HANDLERS)
      {
         return Err(format!(
            "the draft handler sits at {set_at:#x} and {call_at:#x}"
         ));
      }
      Ok(Self::Handler {
         handlers: function_at(callable(get)?),
         set_at:   set_at / WORD,
         call_at:  call_at / WORD,
      })
   }

   unsafe fn run(self, ui: Word, draft: Word, cx: Word) {
      let clear = match self {
         Self::Direct(clear) => clear,
         Self::Handler {
            handlers,
            set_at,
            call_at,
         } => {
            let mut table = [0; Self::HANDLERS];
            unsafe {
               let context = ptr::with_exposed_provenance::<usize>(cx.assume_init());
               handlers(table.as_mut_ptr(), context.read());
            }
            if table[set_at] == 0 || table[call_at] == 0 {
               return;
            }
            function_at(table[call_at])
         },
      };
      unsafe { clear(ui, draft, cx) };
   }
}

fn ready() -> Option<(&'static Setup, Heap)> {
   let setup = SETUP.get().filter(|_| !IDS.is_broken())?;
   Some((setup, Heap::discord()?))
}

impl Setup {
   const unsafe fn id<'a>(&self, command: *const u8) -> Option<&'a str> {
      let id = unsafe { Parts::at(command.add(self.code.command.id_at)) };
      unsafe { words_at(id.start(), id.len) }
   }

   unsafe fn is_ours(&self, command: *const u8) -> bool {
      unsafe { self.id(command) }.is_some_and(|id| id.starts_with(ID))
   }

   unsafe fn give_id(&self, heap: Heap, command: *mut u8, listed: &CatalogPlugin) -> bool {
      let id = format!("{ID}{}", listed.command.name);
      unsafe { heap.replace_text(command.add(self.code.command.id_at), &id) }
   }

   fn ids_are_where_expected(&self, list: *const u8) -> bool {
      let numbered = |command: usize| {
         let id = glance_at_text(command + self.code.command.id_at, LONGEST_ID);
         id.is_some_and(|id| {
            let kind = id.strip_prefix('-').unwrap_or_default();
            !kind.is_empty() && kind.bytes().all(|byte| byte.is_ascii_digit())
         })
      };
      IDS.check(|| {
         let [cap, first, len] = peek(list.expose_provenance())?;
         if cap == 0 && len == 0 {
            return None;
         }
         let good = (1..=cap.min(MOST_LISTED)).contains(&len)
            && (0..len).all(|at| numbered(first + at * self.code.command.size));
         if !good {
            log::warn!(
               "commands: ids aren't where they belong, so Discord's list stays without plugins"
            );
         }
         Some(good)
      })
   }

   unsafe fn give_ids(&self, heap: Heap, listing: &Listing, list: *mut u8) -> bool {
      if !self.ids_are_where_expected(list) {
         return false;
      }
      let listed = unsafe { Parts::at(list) };
      let commands = (0..listed.len)
         .map(|at| unsafe { listed.start().add(at * self.code.command.size) })
         .filter(|&command| unsafe { self.id(command) } == Some(self.shrug.as_str()));
      let ours = Vec::from_iter(commands.skip(1));
      ours.is_empty()
         || ours.len() == listing.commands.len()
            && ours
               .iter()
               .zip(&listing.commands)
               .all(|(&command, listed)| unsafe { self.give_id(heap, command, listed) })
   }

   unsafe fn convert(
      &self,
      heap: Heap,
      out: *mut u8,
      listed: &CatalogPlugin,
      state: Word,
      [intl, intl_table]: [Word; 2],
   ) {
      let [record, nothing] = [listed.at, 0].map(Word::new);
      unsafe {
         if self.code.convert.takes_state {
            (self.convert)(out, state, record, intl, intl_table, nothing);
         } else {
            (self.convert)(out, record, intl, intl_table, nothing, nothing);
         }
         if !self.give_id(heap, out, listed) {
            log::warn!("commands: no id could be made for /{}", listed.command.name);
         }
      }
   }

   fn own_section(&self) -> Option<Sections<'_>> {
      Some(Sections {
         shape:        self.sections.as_ref()?,
         command_size: self.code.command.size,
         heap:         Heap::discord()?,
      })
   }
}

unsafe extern "C" fn collect(out: *mut u8, entries: *mut [usize; 2]) -> *mut u8 {
   let swapped = guarded(|| {
      let (setup, heap) = ready()?;
      let table = &setup.table;
      let entries = unsafe { &mut *entries };
      if *entries != [table.rows.start, table.rows.start + table.rows.bytes()] {
         return None;
      }
      let listing = listing::current(table);
      *entries = [listing.table.start, listing.table.end];
      Some((setup, heap, listing))
   });
   let listed = unsafe { (COLLECT.function())(out, entries) };
   if let Some((setup, heap, listing)) = swapped.flatten()
      && guarded(|| unsafe { setup.give_ids(heap, listing, out) }) != Some(true)
   {
      log::warn!("commands: plugins got no ids yet");
   }
   listed
}

unsafe extern "C" fn push<const N: usize>(list: *mut u8, option: *const u8) -> Word {
   let pushed = unsafe { (PUSH[N].function())(list, option) };
   guarded(|| unsafe { complete_option(list, option) });
   pushed
}

unsafe fn complete_option(list: *const u8, option: *const u8) -> Option<()> {
   let (setup, heap) = ready()?;
   let choices = setup.choices.as_ref()?;
   let newest = options::newest(choices, list.expose_provenance())?;
   let ours = listing::latest().and_then(|listing| listing.option(option.expose_provenance()));
   let Some((command, parameter)) = ours else {
      if unsafe { option.add(option::CHOICES).read() } != 0 {
         CHOICES.learn(options::offers_choices(choices, newest));
      }
      return None;
   };
   if CHOICES.is_broken() || !options::has_no_choices(choices, newest) {
      return None;
   }
   let newest = ptr::with_exposed_provenance_mut(newest);
   let layout = setup.layout.as_ref();
   let offered = options::offered(command, parameter);
   unsafe {
      if let Some(layout) = layout {
         options::limit(heap, layout, newest, parameter);
      }
      options::list(heap, choices, layout, newest, &offered);
   }
   Some(())
}

unsafe extern "C" fn matcher(
   out: *mut u8,
   state: Word,
   channel: Word,
   text: *const u8,
   len: usize,
   intl: Word,
   intl_table: Word,
) -> *mut u8 {
   if unsafe { matches_ours(out, state, words_at(text, len), [intl, intl_table]) } {
      return out;
   }
   unsafe { (MATCHER.function())(out, state, channel, text, len, intl, intl_table) }
}

unsafe extern "C" fn matcher_extra(
   out: *mut u8,
   state: Word,
   channel: Word,
   text: *const u8,
   len: usize,
   now: Word,
   fixed: u8,
   intl: Word,
   intl_table: Word,
) -> *mut u8 {
   if unsafe { matches_ours(out, state, words_at(text, len), [intl, intl_table]) } {
      return out;
   }
   let original = MATCHER_EXTRA.function();
   unsafe { original(out, state, channel, text, len, now, fixed, intl, intl_table) }
}

unsafe fn matches_ours(out: *mut u8, state: Word, line: Option<&str>, intl: [Word; 2]) -> bool {
   let matched = guarded(|| {
      let (setup, heap) = ready()?;
      let (listed, rest) = listing::current(&setup.table).starting(line?.trim_start())?;
      let command = &listed.command;
      let names = command.parameters.iter().map(|option| option.name.as_str());
      let names = Vec::from_iter(names);
      for option in suggested(command) {
         let written = suggestions::written_for(rest, &option.name, &names);
         suggestions::typed(&command.name, &option.name, written);
      }
      Some((setup, heap, listed, rest, heap.text(section::NAME)?))
   });
   let Some((setup, heap, listed, rest, section)) = matched.flatten() else {
      return false;
   };
   unsafe {
      setup.convert(heap, out, listed, state, intl);
      let after = out.add(setup.code.command.size);
      section.write(after);
      after.add(3 * WORD).write(0);
      put_word(after, 4 * WORD, rest.as_ptr().expose_provenance());
      put_word(after, 5 * WORD, rest.len());
   }
   true
}

unsafe extern "C" fn by_id(
   out: *mut u8,
   state: Word,
   channel: Word,
   id: *const u8,
   len: usize,
   intl: Word,
   intl_table: Word,
) -> *mut u8 {
   let picked = guarded(|| {
      let (setup, heap) = ready()?;
      let name = unsafe { words_at(id, len) }?.strip_prefix(ID)?;
      Some((setup, heap, listing::current(&setup.table).named(name)?))
   });
   unsafe {
      match picked.flatten() {
         Some((setup, heap, listed)) => {
            setup.convert(heap, out, listed, state, [intl, intl_table]);
            out
         },
         None => (BY_ID.function())(out, state, channel, id, len, intl, intl_table),
      }
   }
}

unsafe extern "C" fn submitted(
   out: *mut u8,
   client: Word,
   channel: u64,
   text: *const u8,
   len: usize,
   flag: Word,
) -> *mut u8 {
   run::submitted(channel);
   unsafe { (SUBMIT.function())(out, client, channel, text, len, flag) }
}

unsafe extern "C" fn execute(
   out: *mut u8,
   a: Word,
   b: Word,
   letters: *const u8,
   len: usize,
   entry: Word,
   options: *mut u8,
) -> *mut u8 {
   let called = guarded(|| {
      let (setup, _) = ready()?;
      let name = unsafe { words_at(letters, len) }?;
      let command = &listing::current(&setup.table).named(name)?.command;
      let given = options::given(options.expose_provenance());
      Some((setup, command, run::meant(&command.name, given)))
   });
   let result = unsafe { (EXECUTE.function())(out, a, b, letters, len, entry, options) };
   if let Some((setup, command, arguments)) = called.flatten() {
      let answered = guarded(|| {
         let done = run::run(command, arguments);
         unsafe { run::answer(Heap::discord()?, out, setup.tag_for_ok, &done) }
      });
      match answered.flatten() {
         Some(clears) => CLEAR.set(clears),
         None => log::warn!("commands: /{} never answered", command.name),
      }
   }
   result
}

unsafe extern "C" fn runner(
   ui: Word,
   client: Word,
   text: *const u8,
   len: usize,
   draft: Word,
   cx: Word,
) -> Word {
   CLEAR.set(false);
   let ran = unsafe { (RUNNER.function())(ui, client, text, len, draft, cx) };
   if CLEAR.take()
      && let Some(setup) = SETUP.get()
   {
      unsafe { setup.clear.run(ui, draft, cx) };
   }
   ran
}

unsafe extern "C" fn used(
   ui: Word,
   flag: Word,
   command: *const u8,
   location: *const u8,
   len: usize,
   extra: Word,
) {
   let original = USED.function();
   let is_ours = |setup: &Setup| unsafe { setup.is_ours(command) };
   if guarded(|| SETUP.get().is_some_and(is_ours)) == Some(false) {
      unsafe { original(ui, flag, command, location, len, extra) };
   }
}

unsafe extern "C" fn browse(
   out: *mut u8,
   a: Word,
   b: Word,
   c: Word,
   d: Word,
   e: Word,
   f: Word,
) -> *mut u8 {
   let listed = unsafe { (BROWSE.function())(out, a, b, c, d, e, f) };
   if let Some(setup) = SETUP.get().filter(|setup| setup.sections.is_some()) {
      let split = guarded(|| {
         let is_ours = |command| unsafe { setup.is_ours(command) };
         unsafe { setup.own_section()?.split_off(out, is_ours) }.then_some(())
      });
      if split.flatten().is_none() {
         log::warn!("commands: no section named Velacord in the list");
      }
   }
   listed
}

unsafe fn name(command: *const u8) -> Slice {
   let named = unsafe { (NAME.function())(command) };
   if !named.start.is_null() {
      return named;
   }
   let ours = guarded(|| {
      let (setup, _) = ready()?;
      let name = unsafe { setup.id(command) }?.strip_prefix(ID)?;
      let listed = listing::current(&setup.table).named(name)?;
      Some(listed.command.name.as_str())
   });
   ours.flatten().map_or(named, |name| {
      Slice {
         start: name.as_ptr(),
         len:   name.len(),
      }
   })
}

unsafe fn typed(env: *mut u8) -> Slice {
   let listed = unsafe { (TYPED.function())(env) };
   if let Some(setup) = SETUP.get()
      && let Some(sections) = setup.own_section()
      && !listed.start.is_null()
   {
      let is_ours = |command| unsafe { setup.is_ours(command) };
      let label = || unsafe { sections.label(listed.start.cast_mut(), listed.len, is_ours) };
      if guarded(label) != Some(true) {
         log::warn!("built-in commands: a plugin command keeps Discord's section name");
      }
   }
   listed
}

#[cfg(test)]
mod tests {
   use super::*;

   const NOWHERE: Callee = Callee {
      at:     0x1000,
      out_x8: false,
   };

   #[test]
   fn a_draft_handler_has_to_sit_in_the_table() {
      let handler = |set_at, call_at| {
         ClearDraft::new(Clear::Handler {
            get: NOWHERE,
            set_at,
            call_at,
         })
      };
      let last = (ClearDraft::HANDLERS - 1) * WORD;
      assert!(handler(WORD, last).is_ok());
      assert!(handler(WORD, last + WORD).is_err());
      assert!(handler(WORD + 1, last).is_err());
   }

   #[test]
   fn a_handler_only_runs_when_it_is_set() {
      thread_local! {
         static CALLS: Cell<usize> = const { Cell::new(0) };
      }
      unsafe extern "C" fn clear(_: Word, _: Word, _: Word) -> Word {
         CALLS.set(CALLS.get() + 1);
         Word::new(0)
      }
      unsafe extern "C" fn handlers(table: *mut usize, context: usize) -> Word {
         unsafe {
            table.add(1).write(context);
            table.add(2).write(clear as *const () as usize);
         }
         Word::new(0)
      }
      let draft = ClearDraft::new(Clear::Handler {
         get:     Callee {
            at: handlers as *const () as usize,
            ..NOWHERE
         },
         set_at:  WORD,
         call_at: 2 * WORD,
      });
      let draft = draft.unwrap();
      for (context, calls) in [(0_usize, 0), (1, 1)] {
         let nothing = Word::new(0);
         let context = Word::new((&raw const context).expose_provenance());
         unsafe { draft.run(nothing, nothing, context) };
         assert_eq!(CALLS.get(), calls);
      }
   }
}
