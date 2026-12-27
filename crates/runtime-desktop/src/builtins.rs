use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashMap,
   mem::MaybeUninit,
   sync::{
      Arc,
      Condvar,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicU8,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   arguments::{
      self,
      Argument,
      Attachment,
      Choice,
      Input,
      Parameter,
      ParameterKind,
      Value,
   },
   wasm::commands::Suggestion,
};
use phoenix_sigs::locate::commands::{
   BuiltinChoices,
   BuiltinCode,
   BuiltinLookup,
   BuiltinRun,
   BuiltinSections,
   BuiltinTable,
   CHOICE_INTEGER,
   Callee,
   Clear,
   LOOKUP_ARGS,
   LOOKUP_EXTRA_ARGS,
   OptionLayout,
   entry,
   option,
};

use crate::{
   commands::{
      self,
      Entry,
      Outcome,
   },
   os::{
      DesktopOs,
      Os,
   },
};

type Word = MaybeUninit<usize>;
const WORD: usize = size_of::<usize>();
type CollectFn = unsafe extern "C" fn(*mut u8, *mut usize) -> *mut u8;
type ConvertFn = unsafe extern "C" fn(*mut u8, Word, Word, Word, Word, Word) -> *mut u8;
type LookupFn = unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, Word) -> *mut u8;
type LookupExtraFn =
   unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, u8, Word, Word) -> *mut u8;
const _: () = assert!(LOOKUP_ARGS == 7 && LOOKUP_EXTRA_ARGS == 9);
type SubmitFn = unsafe extern "C" fn(*mut u8, Word, u64, *const u8, usize, Word) -> *mut u8;
type ExecuteFn =
   unsafe extern "C" fn(*mut u8, Word, Word, *const u8, usize, Word, *mut u8) -> *mut u8;
type RunnerFn = unsafe extern "C" fn(Word, Word, *const u8, usize, Word, Word) -> Word;
type ClearFn = unsafe extern "C" fn(Word, Word, Word) -> Word;
type HandlersFn = unsafe extern "C" fn(*mut usize, usize) -> Word;

const HANDLER_WORDS: usize = 64;

#[derive(Clone, Copy)]
enum ClearDraft {
   Direct(ClearFn),
   Handler {
      get:     HandlersFn,
      set_at:  usize,
      call_at: usize,
   },
}

impl ClearDraft {
   fn of(clear: Clear) -> Result<Self, String> {
      match clear {
         Clear::Direct(func) => {
            Ok(Self::Direct(unsafe {
               std::mem::transmute::<usize, ClearFn>(func)
            }))
         },
         Clear::Handler {
            get,
            set_at,
            call_at,
         } => {
            let fits = |at: usize| at.is_multiple_of(WORD) && at / WORD < HANDLER_WORDS;
            if !fits(set_at) || !fits(call_at) {
               return Err(format!(
                  "the draft handler sits at {set_at:#x} and {call_at:#x}"
               ));
            }
            let func = if get.slot_x8 {
               crate::sret_wrap(get.func).map_err(|err| err.to_string())?
            } else {
               get.func
            };
            Ok(Self::Handler {
               get:     unsafe { std::mem::transmute::<usize, HandlersFn>(func) },
               set_at:  set_at / WORD,
               call_at: call_at / WORD,
            })
         },
      }
   }

   unsafe fn run(self, ui: Word, draft: Word, cx: Word) {
      match self {
         Self::Direct(clear) => {
            unsafe { clear(ui, draft, cx) };
         },
         Self::Handler {
            get,
            set_at,
            call_at,
         } => {
            let mut handlers = [0_usize; HANDLER_WORDS];
            unsafe { get(handlers.as_mut_ptr(), *(cx.assume_init() as *const usize)) };
            if handlers[set_at] != 0 && handlers[call_at] != 0 {
               let clear = unsafe { std::mem::transmute::<usize, ClearFn>(handlers[call_at]) };
               unsafe { clear(ui, draft, cx) };
            }
         },
      }
   }
}
type NameFn = unsafe fn(*const u8) -> Pair;
type TypedFn = unsafe fn(*mut u8) -> Pair;
type ListFn = unsafe extern "C" fn(*mut u8, Word, Word, Word, Word, Word, Word) -> *mut u8;
type UsedFn = unsafe extern "C" fn(Word, Word, *const u8, *const u8, usize, Word);
type PushFn = unsafe extern "C" fn(*mut u8, *const u8) -> Word;

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair {
   ptr: *const u8,
   len: usize,
}

const RC_COUNTS: usize = 2 * WORD;
const KEY: &str = "VELACORD_PLUGIN_COMMAND";
const SECTION: &str = "Velacord";
const MATCHER_TAKES_OVER: bool = true;
const SECTION_APP: usize = 1;
const ID: &str = "-velacord-";
const RUN_WAIT: Duration = Duration::from_millis(250);
const SEND: usize = 0;
const OPENED: usize = 0xA;
const FAILED: usize = usize::MAX;
const ACTION_WORDS: usize = 5;
const INTEGER: usize = 1 << 63;
const NUMBER: usize = INTEGER + 1;
const BOOLEAN: usize = INTEGER + 2;
const USER: usize = INTEGER + 3;
const CHANNEL: usize = INTEGER + 4;
const ROLE: usize = INTEGER + 5;
const MENTIONABLE: usize = INTEGER + 6;
const MAX_TEXT: usize = 4000;
const OPTION_SIZE: usize = 0x30;
const OPTION_VALUE: usize = 0x18;
const NONE: usize = usize::MAX;
const MAX_CHOICES: usize = 25;
const MAX_OPTIONS: usize = 25;
const UNSURE: u8 = 0;
const FITS: u8 = 1;
const BROKEN: u8 = 2;
static CHOICES_FIT: AtomicU8 = AtomicU8::new(UNSURE);
static IDS_FIT: AtomicU8 = AtomicU8::new(UNSURE);

static COLLECT: OnceLock<CollectFn> = OnceLock::new();
static MATCHER: OnceLock<LookupFn> = OnceLock::new();
static MATCHER_EXTRA: OnceLock<LookupExtraFn> = OnceLock::new();
static BY_ID: OnceLock<LookupFn> = OnceLock::new();
static SUBMIT: OnceLock<SubmitFn> = OnceLock::new();
static EXECUTE: OnceLock<ExecuteFn> = OnceLock::new();
static RUNNER: OnceLock<RunnerFn> = OnceLock::new();
static NAME: OnceLock<NameFn> = OnceLock::new();
static TYPED: OnceLock<TypedFn> = OnceLock::new();
static BROWSE: OnceLock<ListFn> = OnceLock::new();
static USED: OnceLock<UsedFn> = OnceLock::new();
static PUSH: [OnceLock<PushFn>; 2] = [OnceLock::new(), OnceLock::new()];
static STATE: OnceLock<State> = OnceLock::new();

thread_local! {
   static SUBMITTED: Cell<u64> = const { Cell::new(0) };
   static CLEAR: Cell<bool> = const { Cell::new(false) };
   static SUBMITS: Cell<u64> = const { Cell::new(0) };
   static RAN: RefCell<Option<Ran>> = const { RefCell::new(None) };
}

struct Ran {
   submit: u64,
   name:   String,
   at:     Instant,
   done:   Done,
}

#[derive(Clone)]
enum Done {
   Ran(Option<String>),
   Refused,
}

const REPLAY_FOR: Duration = Duration::from_secs(2);

struct State {
   table:    BuiltinTable,
   code:     BuiltinCode,
   choices:  Option<BuiltinChoices>,
   layout:   Option<OptionLayout>,
   sections: Option<BuiltinSections>,
   convert:  ConvertFn,
   clear:    ClearDraft,
   ok_tag:   Option<usize>,
   shrug:    String,
}

static CURRENT: Mutex<Option<(u64, &'static Generation)>> = Mutex::new(None);
static BUILT: Mutex<Vec<&'static Generation>> = Mutex::new(Vec::new());
const MOST_BUILT: usize = 64;

struct Generation {
   start:    usize,
   end:      usize,
   commands: Vec<(usize, Entry)>,
   options:  Vec<usize>,
}

static SUGGESTED: Mutex<Option<Suggested>> = Mutex::new(None);
static OFFERED: Mutex<Option<Offered>> = Mutex::new(None);
type Offered = HashMap<(String, String, String), String>;
const MOST_OFFERED: usize = 4096;
type Suggested = HashMap<(String, String), (String, Vec<Suggestion>)>;

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::BUILTIN_TABLE.get(ix).and_then(|table| {
      Ok((
         table,
         crate::located::BUILTIN_CODE.get(ix)?,
         crate::located::SUBMIT.get(ix)?,
         crate::located::BUILTIN_RUN.get(ix)?,
         crate::located::BUILTIN_LOOKUP.get(ix)?,
         crate::located::BUILTIN_ANALYTICS.get(ix)?,
      ))
   });
   let off = |why: &dyn std::fmt::Display| {
      log::warn!("built-in commands: {why}, so plugin commands are not listed");
   };
   let (table, code, submit, run, lookup, analytics) = match located {
      Ok(located) => located,
      Err(err) => return off(&err),
   };
   let choices = crate::located::BUILTIN_CHOICES
      .get(ix)
      .inspect_err(|err| log::warn!("built-in commands: {err}, so they list no suggestions"))
      .ok();
   let layout = crate::located::BUILTIN_OPTIONS
      .get(ix)
      .inspect_err(|err| {
         log::warn!("built-in commands: {err}, so their options take no bounds or channel types");
      })
      .ok();
   let sections = crate::located::BUILTIN_SECTIONS
      .get(ix)
      .inspect_err(|err| log::warn!("built-in commands: {err}, so they list as Built-In"))
      .ok();
   let convert = if code.convert.slot_x8 {
      crate::sret_wrap(code.convert.func)
   } else {
      Ok(code.convert.func)
   };
   let convert = match convert {
      Ok(convert) => convert,
      Err(err) => return off(&err),
   };
   let clear = match ClearDraft::of(run.clear) {
      Ok(clear) => clear,
      Err(err) => return off(&err),
   };
   if let Err(why) = fits(&table, &code, &run, layout.as_ref(), choices.as_ref()) {
      return off(&why);
   }
   let ok_tag = match run.ok_tag.map(usize::try_from).transpose() {
      Ok(ok_tag) => ok_tag,
      Err(err) => return off(&err),
   };
   let kind =
      unsafe { *((table.shrug + table.key_at + entry::FLAGS * WORD + entry::KIND) as *const u8) };
   if !unsafe { hook_runs(image, &code, submit, &run, lookup, analytics) } {
      return off(&"a hook failed");
   }
   let (choices, sections) = unsafe { hook_lists(image, choices, sections) };
   log::info!(
      "built-in commands: listed from {:#x}, run at {:#x}, {} suggestions, {} section",
      code.collect.func,
      run.execute.func,
      if choices.is_some() { "with" } else { "without" },
      sections.map_or("in Discord's", |_| "in their own"),
   );
   let _ = STATE.set(State {
      table,
      code,
      clear,
      choices,
      layout,
      sections,
      convert: unsafe { std::mem::transmute::<usize, ConvertFn>(convert) },
      ok_tag,
      shrug: format!("-{kind}"),
   });
}

fn fits(
   table: &BuiltinTable,
   code: &BuiltinCode,
   run: &BuiltinRun,
   layout: Option<&OptionLayout>,
   choices: Option<&BuiltinChoices>,
) -> Result<(), String> {
   if code.command_size < code.id_at + 3 * WORD || !code.command_size.is_multiple_of(WORD) {
      return Err(format!(
         "a command of {:#x} bytes can't hold its id at {:#x}",
         code.command_size, code.id_at
      ));
   }
   if table.stride < table.key_at + (entry::FLAGS + 1) * WORD
      || table.stride < table.name_at + 2 * WORD
   {
      return Err(format!(
         "a {:#x}-byte built-in can't hold its fields",
         table.stride
      ));
   }
   let action = usize::from(run.ok_tag.is_some()) * WORD;
   if run.result_size < action + ACTION_WORDS * WORD {
      return Err(format!(
         "a {:#x}-byte result can't hold an action at {action:#x}",
         run.result_size
      ));
   }
   if let Some(choices) = choices
      && (choices.choices_at + 3 * WORD > choices.option_size
         || choices.choice_value_at + 3 * WORD > choices.choice_size
         || choices.choice_size < 7 * WORD)
   {
      return Err(format!(
         "converted options don't hold their choices: {choices:x?}"
      ));
   }
   if let (Some(layout), Some(choices)) = (layout, choices) {
      let bounds = [
         (&layout.min_value, 8),
         (&layout.max_value, 8),
         (&layout.min_length, 4),
         (&layout.max_length, 4),
      ];
      let inside = bounds.iter().all(|(bound, size)| {
         bound.tag_at + usize::from(bound.tag_size) <= choices.option_size
            && bound.value_at + size <= choices.option_size
      }) && layout.channel_types_at + 3 * WORD <= choices.option_size;
      if !inside {
         return Err(format!(
            "converted options of {:#x} bytes don't hold {layout:x?}",
            choices.option_size
         ));
      }
   }
   Ok(())
}

fn peek<const N: usize>(addr: usize) -> Option<[usize; N]> {
   let bytes = Os::read_memory(addr, N * WORD)?;
   let mut words = [0; N];
   for (word, chunk) in words.iter_mut().zip(bytes.as_chunks::<WORD>().0) {
      *word = usize::from_ne_bytes(*chunk);
   }
   (bytes.len() == N * WORD).then_some(words)
}

fn peek_string(addr: usize) -> Option<[usize; 3]> {
   let [cap, ptr, len] = peek::<3>(addr)?;
   (len <= cap && isize::try_from(cap).is_ok() && (cap == 0 || ptr != 0)).then_some([cap, ptr, len])
}

fn peek_text(addr: usize, most: usize) -> Option<String> {
   let [_, ptr, len] = peek_string(addr)?;
   if len == 0 {
      return Some(String::new());
   }
   if len > most {
      return None;
   }
   String::from_utf8(Os::read_memory(ptr, len)?).ok()
}

macro_rules! hook {
   ($image:expr, $callee:expr => $detour:path, $orig:expr) => {
      hook(
         $image,
         $callee,
         $detour as *const () as usize,
         $orig,
         stringify!($detour),
      )
   };
}

unsafe fn hook_lists(
   image: &Image<'static>,
   choices: Option<BuiltinChoices>,
   sections: Option<BuiltinSections>,
) -> (Option<BuiltinChoices>, Option<BuiltinSections>) {
   let choices = choices.filter(|choices| unsafe {
      match choices.push[..] {
         [one] => hook!(image, one => push::<0>, &PUSH[0]),
         [one, two] => {
            hook!(image, one => push::<0>, &PUSH[0]) && hook!(image, two => push::<1>, &PUSH[1])
         },
         _ => false,
      }
   });
   let sections = sections.filter(|sections| unsafe {
      hook!(image, sections.browse => browse, &BROWSE)
         && hook!(image, callee(sections.typed) => typed, &TYPED)
   });
   (choices, sections)
}

unsafe fn hook_runs(
   image: &Image<'static>,
   code: &BuiltinCode,
   submit: Callee,
   run: &BuiltinRun,
   lookup: BuiltinLookup,
   analytics: Callee,
) -> bool {
   let hooked = unsafe {
      [
         hook!(image, code.collect => collect, &COLLECT),
         if code.extra_args {
            hook!(image, code.matcher => matcher_extra, &MATCHER_EXTRA)
         } else {
            hook!(image, code.matcher => matcher, &MATCHER)
         },
         hook!(image, code.by_id => by_id, &BY_ID),
         hook!(image, submit => submit_detour, &SUBMIT),
         hook!(image, run.execute => execute, &EXECUTE),
         hook!(image, run.runner => runner, &RUNNER),
         hook!(image, callee(lookup.name) => name, &NAME),
         hook!(image, analytics => used, &USED),
      ]
   };
   !hooked.contains(&false)
}

unsafe fn hook<F: Copy>(
   image: &Image<'static>,
   callee: Callee,
   detour: usize,
   orig: &OnceLock<F>,
   what: &str,
) -> bool {
   let what = format!("built-in commands: {what} hook failed");
   let hooked = if callee.slot_x8 {
      unsafe { crate::hook_sret::<F>(image, callee.func, detour, &what) }
   } else {
      unsafe { crate::hook::<F>(image, callee.func, detour, &what) }
   };
   hooked.is_some_and(|hooked| orig.set(hooked).is_ok())
}

fn orig<F: Copy>(hooked: &OnceLock<F>) -> F {
   *hooked.get().expect("a detour only runs once hooked")
}

const fn callee(func: usize) -> Callee {
   Callee {
      func,
      slot_x8: false,
   }
}

fn active() -> bool {
   STATE.get().is_some()
      && IDS_FIT.load(Ordering::Acquire) != BROKEN
      && matches!(crate::discord::host_allocator(), (Some(_), Some(_)))
}

fn lists(entry: &Entry) -> bool {
   let named = entry.name.split(' ').all(|word| {
      !word.is_empty()
         && word.len() <= 32
         && word.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
         })
   });
   let first = entry.name.split(' ').next().unwrap_or_default();
   named
      && STATE
         .get()
         .is_some_and(|state| !state.table.names.iter().any(|name| name == first))
}

fn flattened(entry: Entry) -> Vec<Entry> {
   if entry.subcommands.is_empty() {
      return vec![entry];
   }
   arguments::leaves(&entry.subcommands)
      .into_iter()
      .map(|leaf| {
         Entry {
            name:        format!("{} {}", entry.name, leaf.path.join(" ")),
            description: leaf.description,
            plugin:      entry.plugin.clone(),
            parameters:  leaf.parameters,
            subcommands: Vec::new(),
         }
      })
      .collect()
}

fn listed(parameters: &[Parameter]) -> impl Iterator<Item = &Parameter> {
   parameters
      .iter()
      .filter(|parameter| parameter.kind != ParameterKind::Attachment)
}

fn current() -> Option<&'static Generation> {
   let state = STATE.get()?;
   if !active() {
      return None;
   }
   let version = commands::generation();
   let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some((seen, built)) = *current
      && seen == version
   {
      return Some(built);
   }
   let entries = commands::entries()
      .into_iter()
      .flat_map(flattened)
      .filter(lists)
      .collect::<Vec<_>>();
   let mut kept = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
   let found = kept.iter().copied().find(|built| {
      built.commands.len() == entries.len()
         && built
            .commands
            .iter()
            .zip(&entries)
            .all(|((_, was), now)| was == now)
   });
   let built = found.unwrap_or_else(|| {
      let built: &'static Generation = Box::leak(Box::new(build(&state.table, entries)));
      if kept.len() < MOST_BUILT {
         kept.push(built);
      }
      built
   });
   drop(kept);
   for (_, command) in &built.commands {
      for parameter in command
         .parameters
         .iter()
         .filter(|parameter| parameter.suggested)
      {
         refresh(&command.name, &parameter.name, String::new());
      }
   }
   *current = Some((version, built));
   drop(current);
   Some(built)
}

fn build(table: &BuiltinTable, entries: Vec<Entry>) -> Generation {
   let size = table.count * table.stride;
   let (discord, shrug) = unsafe {
      (
         std::slice::from_raw_parts(table.table as *const u8, size),
         std::slice::from_raw_parts(table.shrug as *const u8, table.stride),
      )
   };
   let words = (size + entries.len() * table.stride).div_ceil(WORD);
   let copy: &'static mut [usize] = Vec::leak(vec![0; words]);
   let bytes =
      unsafe { std::slice::from_raw_parts_mut(copy.as_mut_ptr().cast::<u8>(), words * WORD) };
   bytes[..size].copy_from_slice(discord);
   let mut commands = Vec::with_capacity(entries.len());
   let mut lists = Vec::with_capacity(entries.len());
   for (at, command) in entries.into_iter().enumerate() {
      let start = size + at * table.stride;
      let slot = &mut bytes[start..start + table.stride];
      slot.copy_from_slice(shrug);
      let description = if command.description.is_empty() {
         &command.plugin
      } else {
         &command.description
      };
      let options = options(&command.parameters);
      put_str(slot, table.name_at, leak_str(&command.name));
      put_str(slot, table.key_at, KEY);
      put_str(
         slot,
         table.key_at + entry::DESCRIPTION * WORD,
         leak_str(description),
      );
      put_words(slot, table.key_at + entry::OPTIONS * WORD, [
         options,
         listed(&command.parameters).count(),
      ]);
      lists.push(options);
      commands.push((slot.as_ptr() as usize, command));
   }
   let start = bytes.as_ptr() as usize;
   Generation {
      start,
      end: start + size + commands.len() * table.stride,
      commands,
      options: lists,
   }
}

fn options(parameters: &[Parameter]) -> usize {
   let parameters = listed(parameters).collect::<Vec<_>>();
   if parameters.is_empty() {
      return align_of::<usize>();
   }
   let words = (parameters.len() * option::SIZE).div_ceil(WORD);
   let list: &'static mut [usize] = Vec::leak(vec![0; words]);
   let bytes = unsafe {
      std::slice::from_raw_parts_mut(
         list.as_mut_ptr().cast::<u8>(),
         parameters.len() * option::SIZE,
      )
   };
   for (slot, parameter) in bytes
      .as_chunks_mut::<{ option::SIZE }>()
      .0
      .iter_mut()
      .zip(parameters)
   {
      put_str(slot, option::NAME, leak_str(&parameter.name));
      put_str(slot, option::KEY, KEY);
      put_str(slot, option::DESCRIPTION, leak_str(&parameter.description));
      slot[option::REQUIRED] = u8::from(parameter.required);
      slot[option::NAMED] = 1;
      slot[option::TYPE..option::TYPE + 4]
         .copy_from_slice(&u32::from(parameter.kind.discord_type()).to_ne_bytes());
   }
   bytes.as_ptr() as usize
}

fn leak_str(text: &str) -> &'static str {
   Box::leak(text.to_owned().into_boxed_str())
}

fn put_str(slot: &mut [u8], at: usize, text: &'static str) {
   put_words(slot, at, [text.as_ptr() as usize, text.len()]);
}

fn put_words<const N: usize>(slot: &mut [u8], at: usize, words: [usize; N]) {
   for (word, value) in slot[at..at + N * WORD]
      .as_chunks_mut::<WORD>()
      .0
      .iter_mut()
      .zip(words)
   {
      *word = value.to_ne_bytes();
   }
}

const unsafe fn read_word(base: *const u8, at: usize) -> usize {
   usize::from_ne_bytes(unsafe { base.add(at).cast::<[u8; WORD]>().read() })
}

const unsafe fn write_word(base: *mut u8, at: usize, value: usize) {
   unsafe { base.add(at).cast::<[u8; WORD]>().write(value.to_ne_bytes()) }
}

fn host_string(text: &str) -> Option<[usize; 3]> {
   let (Some(alloc), _) = crate::discord::host_allocator() else {
      return None;
   };
   if text.is_empty() {
      return Some([0, 1, 0]);
   }
   let fresh = unsafe { alloc(text.len(), 1) };
   if fresh.is_null() {
      return None;
   }
   unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), fresh, text.len()) };
   Some([text.len(), fresh as usize, text.len()])
}

unsafe fn replace_string(at: *mut u8, text: &str) -> bool {
   let (_, Some(dealloc)) = crate::discord::host_allocator() else {
      return false;
   };
   let Some([cap, ptr, len]) = host_string(text) else {
      return false;
   };
   unsafe {
      let (old_cap, old) = (read_word(at, 0), read_word(at, WORD));
      if old_cap != 0 && isize::try_from(old_cap).is_ok() {
         dealloc(old as *mut u8, old_cap, 1);
      }
      write_word(at, 0, cap);
      write_word(at, WORD, ptr);
      write_word(at, 2 * WORD, len);
   }
   true
}

unsafe extern "C" fn collect(out: *mut u8, iter: *mut usize) -> *mut u8 {
   let orig = orig(&COLLECT);
   let copy = STATE.get().and_then(|state| {
      let copy = std::panic::catch_unwind(current).ok().flatten()?;
      let table = &state.table;
      let end = table.table + table.count * table.stride;
      unsafe {
         if *iter != table.table || *iter.add(1) != end {
            return None;
         }
         *iter = copy.start;
         *iter.add(1) = copy.end;
      }
      Some((state, copy))
   });
   let listed = unsafe { orig(out, iter) };
   if let Some((state, copy)) = copy {
      let named = std::panic::catch_unwind(|| {
         ids_fit(state, out) && unsafe { name_listed(state, copy, out) }
      });
      if !matches!(named, Ok(true)) {
         log::warn!("built-in commands: the plugin commands' ids are not set");
      }
   }
   listed
}

fn ids_fit(state: &State, vec: *const u8) -> bool {
   if IDS_FIT.load(Ordering::Acquire) != UNSURE {
      return IDS_FIT.load(Ordering::Acquire) == FITS;
   }
   let size = state.code.command_size;
   let Some([cap, items, len]) = peek::<3>(vec as usize) else {
      return false;
   };
   if len == 0 && cap == 0 {
      return false;
   }
   let fits = (1..=cap.min(256)).contains(&len)
      && (0..len).all(|at| {
         peek_text(items + at * size + state.code.id_at, 32).is_some_and(|id| {
            id.strip_prefix('-')
               .is_some_and(|kind| !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_digit()))
         })
      });
   if fits {
      let _ = IDS_FIT.compare_exchange(UNSURE, FITS, Ordering::AcqRel, Ordering::Acquire);
   } else {
      IDS_FIT.store(BROKEN, Ordering::Release);
      log::warn!(
         "built-in commands: listed commands hold no id where expected, so plugin commands are \
          not listed"
      );
   }
   fits
}

unsafe fn name_listed(state: &State, copy: &Generation, vec: *mut u8) -> bool {
   let size = state.code.command_size;
   let (items, len) = unsafe { (read_word(vec, WORD) as *mut u8, read_word(vec, 2 * WORD)) };
   let shrugs = (0..len)
      .map(|at| unsafe { items.add(at * size) })
      .filter(|&command| unsafe { id_of(state, command) } == Some(state.shrug.as_str()))
      .collect::<Vec<_>>();
   match shrugs.split_first() {
      None => true,
      Some((_, ours)) if ours.len() == copy.commands.len() => {
         ours
            .iter()
            .zip(&copy.commands)
            .all(|(&command, (_, entry))| unsafe { made(state, command, entry) })
      },
      Some(_) => false,
   }
}

unsafe fn id_of<'a>(state: &State, command: *const u8) -> Option<&'a str> {
   unsafe {
      let id = command.add(state.code.id_at);
      text_at(read_word(id, WORD) as *const u8, read_word(id, 2 * WORD))
   }
}

unsafe fn made(state: &State, command: *mut u8, entry: &Entry) -> bool {
   unsafe {
      replace_string(
         command.add(state.code.id_at),
         &format!("{ID}{}", entry.name),
      )
   }
}

unsafe fn pushed(orig: PushFn, acc: *mut u8, option: *const u8) -> Word {
   let ret = unsafe { orig(acc, option) };
   let _ = std::panic::catch_unwind(|| {
      let state = STATE.get()?;
      let choices = state.choices.as_ref()?;
      let converted = converted(choices, acc as usize)?;
      let ours = ours(option as usize);
      if ours.is_none() {
         if unsafe { *option.add(option::CHOICES) } != 0 {
            let fits = has_choices(choices, converted);
            if fits {
               let _ =
                  CHOICES_FIT.compare_exchange(UNSURE, FITS, Ordering::AcqRel, Ordering::Acquire);
            } else {
               CHOICES_FIT.store(BROKEN, Ordering::Release);
            }
         }
         return None;
      }
      let (command, parameter) = ours?;
      let fits = CHOICES_FIT.load(Ordering::Acquire) != BROKEN && no_choices(choices, converted);
      if !fits {
         return None;
      }
      let converted = converted as *mut u8;
      unsafe { constrain(state, converted, &parameter) };
      unsafe { fill_choices(state, converted, &offers(&command, &parameter)) };
      Some(())
   });
   ret
}

fn converted(choices: &BuiltinChoices, acc: usize) -> Option<usize> {
   let acc = if choices.acc_behind {
      peek::<1>(acc)?[0]
   } else {
      acc
   };
   let [ptr] = peek::<1>(acc.checked_add(choices.options_ptr_at)?)?;
   let [len] = peek::<1>(acc.checked_add(choices.options_len_at)?)?;
   if ptr == 0 || !ptr.is_multiple_of(WORD) || !(1..=MAX_OPTIONS).contains(&len) {
      return None;
   }
   let converted = ptr.checked_add((len - 1).checked_mul(choices.option_size)?)?;
   Os::read_memory(converted, choices.option_size)?;
   Some(converted)
}

fn has_choices(choices: &BuiltinChoices, option: usize) -> bool {
   let Some([_, ptr, len]) = peek::<3>(option + choices.choices_at) else {
      return false;
   };
   ptr != 0
      && (1..=MAX_CHOICES).contains(&len)
      && peek::<1>(ptr + choices.choice_value_at).is_some_and(|[tag]| tag as u64 == CHOICE_INTEGER)
}

fn no_choices(choices: &BuiltinChoices, option: usize) -> bool {
   peek::<3>(option + choices.choices_at) == Some([0, WORD, 0])
}

unsafe fn constrain(state: &State, option: *mut u8, parameter: &Parameter) {
   let Some(layout) = state.layout.as_ref() else {
      return;
   };
   let bounds = [
      (&layout.min_value, parameter.min_value.map(f64::to_bits), 8),
      (&layout.max_value, parameter.max_value.map(f64::to_bits), 8),
      (&layout.min_length, parameter.min_length.map(u64::from), 4),
      (&layout.max_length, parameter.max_length.map(u64::from), 4),
   ];
   unsafe {
      for (bound, value, size) in bounds {
         let Some(value) = value else {
            continue;
         };
         let tag = 1_u64.to_ne_bytes();
         let tag_size = usize::from(bound.tag_size).min(tag.len());
         let held = std::slice::from_raw_parts(option.add(bound.tag_at), tag_size);
         if held.iter().any(|&byte| byte != 0) {
            continue;
         }
         std::ptr::copy_nonoverlapping(tag.as_ptr(), option.add(bound.tag_at), tag_size);
         std::ptr::copy_nonoverlapping(
            value.to_ne_bytes().as_ptr(),
            option.add(bound.value_at),
            size,
         );
      }
      if !parameter.channel_types.is_empty() {
         put_channel_types(
            option.add(layout.channel_types_at),
            &parameter.channel_types,
         );
      }
   }
}

unsafe fn put_channel_types(list: *mut u8, types: &[u16]) {
   let (Some(alloc), _) = crate::discord::host_allocator() else {
      return;
   };
   unsafe {
      if [0, WORD, 2 * WORD].map(|at| read_word(list, at)) != [0, align_of::<u16>(), 0] {
         return;
      }
      let fresh = alloc(size_of_val(types), align_of::<u16>());
      if fresh.is_null() {
         return;
      }
      std::ptr::copy_nonoverlapping(types.as_ptr().cast::<u8>(), fresh, size_of_val(types));
      write_word(list, 0, types.len());
      write_word(list, WORD, fresh as usize);
      write_word(list, 2 * WORD, types.len());
   }
}

fn offers(command: &str, parameter: &Parameter) -> Vec<Choice> {
   if !parameter.suggested {
      return parameter.choices.clone();
   }
   let key = (command.to_owned(), parameter.name.clone());
   let Some(values) = SUGGESTED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .and_then(|suggested| suggested.get(&key))
      .map(|(_, values)| values.clone())
   else {
      return Vec::new();
   };
   let mut guard = OFFERED.lock().unwrap_or_else(PoisonError::into_inner);
   let offered = guard.get_or_insert_with(HashMap::new);
   if offered.len() > MOST_OFFERED {
      offered.clear();
   }
   offered.extend(values.iter().map(|value| {
      (
         (key.0.clone(), key.1.clone(), value.label.clone()),
         value.value.clone(),
      )
   }));
   drop(guard);
   values
      .into_iter()
      .map(|value| {
         Choice {
            name:  value.label,
            value: Value::Text(value.value),
         }
      })
      .collect()
}

fn choice_value(state: &State, value: &Value) -> Option<[usize; 3]> {
   match value {
      Value::Text(text) => host_string(text),
      Value::Integer(number) => {
         Some([
            usize::try_from(CHOICE_INTEGER).ok()?,
            usize::try_from(number.cast_unsigned()).ok()?,
            0,
         ])
      },
      Value::Number(number) => {
         let tag = state.layout.as_ref()?.choice_number;
         Some([
            usize::try_from(tag).ok()?,
            usize::try_from(number.to_bits()).ok()?,
            0,
         ])
      },
      _ => None,
   }
}

unsafe fn fill_choices(state: &State, option: *mut u8, offers: &[Choice]) {
   let (Some(alloc), _) = crate::discord::host_allocator() else {
      return;
   };
   let Some(choices) = state.choices.as_ref() else {
      return;
   };
   let offers = &offers[..offers.len().min(MAX_CHOICES)];
   unsafe {
      let list = option.add(choices.choices_at);
      if read_word(list, 0) != 0 || read_word(list, 2 * WORD) != 0 || offers.is_empty() {
         return;
      }
      let fresh = alloc(offers.len() * choices.choice_size, WORD);
      if fresh.is_null() {
         return;
      }
      let mut written = 0;
      for offer in offers {
         let (Some(label), Some(value)) =
            (host_string(&offer.name), choice_value(state, &offer.value))
         else {
            break;
         };
         let choice = fresh.add(written * choices.choice_size);
         choice.write_bytes(0, choices.choice_size);
         for (field, words) in [(0, label), (choices.choice_value_at, value)] {
            for (index, word) in words.into_iter().enumerate() {
               write_word(choice, field + index * WORD, word);
            }
         }
         write_word(choice, 3 * WORD, NONE);
         write_word(choice, 6 * WORD, NONE);
         written += 1;
      }
      write_word(list, 0, offers.len());
      write_word(list, WORD, fresh as usize);
      write_word(list, 2 * WORD, written);
   }
}

fn ours(option: usize) -> Option<(String, Parameter)> {
   let (_, current) = (*CURRENT.lock().unwrap_or_else(PoisonError::into_inner))?;
   current
      .commands
      .iter()
      .zip(&current.options)
      .find_map(|((_, command), &start)| {
         let at = option.checked_sub(start)?;
         (at % option::SIZE == 0)
            .then(|| listed(&command.parameters).nth(at / option::SIZE))
            .flatten()
            .map(|parameter| (command.name.clone(), parameter.clone()))
      })
}

unsafe extern "C" fn push<const N: usize>(acc: *mut u8, option: *const u8) -> Word {
   unsafe { pushed(orig(&PUSH[N]), acc, option) }
}

fn refresh(command: &str, parameter: &str, typed: String) {
   let key = (command.to_owned(), parameter.to_owned());
   let picked = OFFERED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .and_then(|offered| offered.get(&(key.0.clone(), key.1.clone(), typed.clone())))
      .cloned();
   let mut suggested = SUGGESTED.lock().unwrap_or_else(PoisonError::into_inner);
   let cached = suggested.get_or_insert_with(HashMap::new);
   if let Some(value) = picked {
      let (_, values) = cached.entry(key).or_default();
      values.retain(|kept| kept.label != typed);
      values.insert(0, Suggestion {
         label: typed,
         value,
      });
      values.truncate(MAX_CHOICES);
      return;
   }
   if cached.get(&key).is_some_and(|(asked, _)| *asked == typed) {
      return;
   }
   let values = cached
      .get(&key)
      .map_or_else(Vec::new, |(_, values)| values.clone());
   cached.insert(key.clone(), (typed.clone(), values));
   drop(suggested);
   let channel = Some(SUBMITTED.get()).filter(|&channel| channel != 0);
   if let Some(asks) = ASKS.get_or_init(suggester) {
      let _ = asks.send((key, typed, channel));
   }
}

type Ask = ((String, String), String, Option<u64>);
static ASKS: OnceLock<Option<mpsc::Sender<Ask>>> = OnceLock::new();

fn suggester() -> Option<mpsc::Sender<Ask>> {
   let (asks, queued) = mpsc::channel::<Ask>();
   let asking = |key: &(String, String), typed: &str| {
      SUGGESTED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .as_ref()
         .and_then(|suggested| suggested.get(key))
         .is_some_and(|(asked, _)| asked == typed)
   };
   std::thread::Builder::new()
      .name("velacord-suggest".to_owned())
      .spawn(move || {
         for (key, typed, channel) in queued {
            if !asking(&key, &typed) {
               continue;
            }
            let values = commands::suggest(&key.0, &key.1, typed.clone(), channel);
            let mut suggested = SUGGESTED.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(values) = values
               && let Some((asked, kept)) = suggested.get_or_insert_with(HashMap::new).get_mut(&key)
               && *asked == typed
            {
               *kept = values;
            }
         }
      })
      .inspect_err(|err| log::error!("built-in commands: {err}"))
      .ok()
      .map(|_| asks)
}

fn named(text: &str) -> Option<(usize, &'static Entry, &str)> {
   current()?.commands.iter().find_map(|(entry, command)| {
      let head = text.get(..command.name.len())?;
      let rest = &text[command.name.len()..];
      (head.eq_ignore_ascii_case(&command.name)
         && rest.chars().next().is_none_or(char::is_whitespace))
      .then_some((*entry, command, rest))
   })
}

unsafe fn convert(
   out: *mut u8,
   entry: usize,
   command: &Entry,
   state: Word,
   intl: Word,
   intl_vtable: Word,
) -> bool {
   let Some(located) = STATE.get() else {
      return false;
   };
   unsafe {
      let (entry, none) = (Word::new(entry), Word::new(0));
      if located.code.takes_state {
         (located.convert)(out, state, entry, intl, intl_vtable, none);
      } else {
         (located.convert)(out, entry, intl, intl_vtable, none, none);
      }
      made(located, out, command)
   }
}

unsafe fn text_at<'a>(text: *const u8, len: usize) -> Option<&'a str> {
   if text.is_null() || len > isize::MAX as usize {
      return None;
   }
   std::str::from_utf8(unsafe { std::slice::from_raw_parts(text, len) }).ok()
}

unsafe extern "C" fn matcher(
   out: *mut u8,
   state: Word,
   channel: Word,
   text: *const u8,
   len: usize,
   intl: Word,
   intl_vtable: Word,
) -> *mut u8 {
   if unsafe { take_over(out, state, text, len, intl, intl_vtable) } {
      return out;
   }
   unsafe { orig(&MATCHER)(out, state, channel, text, len, intl, intl_vtable) }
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
   intl_vtable: Word,
) -> *mut u8 {
   if unsafe { take_over(out, state, text, len, intl, intl_vtable) } {
      return out;
   }
   unsafe {
      orig(&MATCHER_EXTRA)(
         out,
         state,
         channel,
         text,
         len,
         now,
         fixed,
         intl,
         intl_vtable,
      )
   }
}

unsafe fn take_over(
   out: *mut u8,
   state: Word,
   text: *const u8,
   len: usize,
   intl: Word,
   intl_vtable: Word,
) -> bool {
   if !MATCHER_TAKES_OVER {
      return false;
   }
   let typed = unsafe { text_at(text, len) };
   let found = std::panic::catch_unwind(|| {
      let located = STATE.get()?;
      let (entry, command, rest) = named(typed?.trim_start())?;
      for parameter in command
         .parameters
         .iter()
         .filter(|parameter| parameter.suggested)
      {
         let value = pill_value(
            rest,
            &parameter.name,
            command.parameters.iter().map(|other| other.name.as_str()),
         );
         refresh(&command.name, &parameter.name, value.to_owned());
      }
      let section = host_string(SECTION)?;
      Some((located, entry, command, rest, section))
   });
   let Ok(Some((located, entry, command, rest, section))) = found else {
      return false;
   };
   let tail = located.code.command_size;
   unsafe {
      convert(out, entry, command, state, intl, intl_vtable);
      for (index, word) in section.into_iter().enumerate() {
         write_word(out, tail + index * WORD, word);
      }
      out.add(tail + 3 * WORD).write(0);
      write_word(out, tail + 4 * WORD, rest.as_ptr() as usize);
      write_word(out, tail + 5 * WORD, rest.len());
   }
   true
}

fn pill_value<'a, 'b>(
   rest: &'a str,
   name: &str,
   options: impl Iterator<Item = &'b str>,
) -> &'a str {
   let options: Vec<&str> = options.collect();
   let pill_at = |text: &str, at: usize, name: &str| {
      text[at..]
         .strip_prefix(name)
         .is_some_and(|after| after.starts_with(':'))
         && text[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
   };
   let Some(begin) = rest
      .char_indices()
      .map(|(at, _)| at)
      .rfind(|&at| pill_at(rest, at, name))
   else {
      return "";
   };
   let value = &rest[begin + name.len() + 1..];
   let end = value
      .char_indices()
      .filter(|(_, c)| c.is_whitespace())
      .map(|(at, c)| at + c.len_utf8())
      .find(|&at| options.iter().any(|option| pill_at(value, at, option)))
      .unwrap_or(value.len());
   value[..end].trim()
}

unsafe extern "C" fn by_id(
   out: *mut u8,
   state: Word,
   channel: Word,
   id: *const u8,
   len: usize,
   intl: Word,
   intl_vtable: Word,
) -> *mut u8 {
   let orig = orig(&BY_ID);
   if !MATCHER_TAKES_OVER {
      return unsafe { orig(out, state, channel, id, len, intl, intl_vtable) };
   }
   let picked = unsafe { text_at(id, len) };
   let found = std::panic::catch_unwind(|| {
      let name = picked?.strip_prefix(ID)?;
      current()?
         .commands
         .iter()
         .find(|(_, command)| command.name == name)
         .map(|(entry, command)| (*entry, command))
   });
   let Ok(Some((entry, command))) = found else {
      return unsafe { orig(out, state, channel, id, len, intl, intl_vtable) };
   };
   unsafe { convert(out, entry, command, state, intl, intl_vtable) };
   out
}

unsafe extern "C" fn submit_detour(
   out: *mut u8,
   client: Word,
   channel: u64,
   text: *const u8,
   len: usize,
   flag: Word,
) -> *mut u8 {
   let orig = orig(&SUBMIT);
   SUBMITTED.set(channel);
   SUBMITS.set(SUBMITS.get().wrapping_add(1));
   unsafe { orig(out, client, channel, text, len, flag) }
}

unsafe extern "C" fn execute(
   out: *mut u8,
   a1: Word,
   a2: Word,
   name: *const u8,
   len: usize,
   matched: Word,
   options: *mut u8,
) -> *mut u8 {
   let orig = orig(&EXECUTE);
   let called = unsafe { text_at(name, len) };
   let found = std::panic::catch_unwind(|| {
      let name = called?;
      let (_, command) = current()?
         .commands
         .iter()
         .find(|(_, command)| command.name.eq_ignore_ascii_case(name))?;
      let arguments = arguments(options as usize);
      Some((command.clone(), chosen(&command.name, arguments)))
   });
   let result = unsafe { orig(out, a1, a2, name, len, matched, options) };
   if let Ok(Some((command, arguments))) = found {
      let answered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
         let done = ran(&command, arguments);
         unsafe { answer(out, &done) }
      }));
      if !matches!(answered, Ok(true)) {
         log::warn!("built-in commands: /{} got no answer", command.name);
      }
   }
   result
}

fn ran(command: &Entry, arguments: Vec<Argument>) -> Done {
   let channel = Some(SUBMITTED.get())
      .filter(|&channel| channel != 0)
      .or_else(drawn_channel)
      .map_or_else(String::new, |channel| channel.to_string());
   let submit = SUBMITS.get();
   let replayed = RAN.with_borrow(|ran| {
      ran.as_ref()
         .filter(|ran| {
            ran.submit == submit && ran.name == command.name && ran.at.elapsed() < REPLAY_FOR
         })
         .map(|ran| ran.done.clone())
   });
   replayed.unwrap_or_else(|| {
      let done = start(command, arguments, channel);
      RAN.set(Some(Ran {
         submit,
         name: command.name.clone(),
         at: Instant::now(),
         done: done.clone(),
      }));
      done
   })
}

unsafe fn answer(out: *mut u8, done: &Done) -> bool {
   let Some(state) = STATE.get() else {
      return false;
   };
   let (_, Some(dealloc)) = crate::discord::host_allocator() else {
      return false;
   };
   let text = match done {
      Done::Ran(Some(text)) if !text.is_empty() => host_string(text),
      _ => None,
   };
   let clear = unsafe {
      write_answer(out.cast(), state.ok_tag, done, text, |ptr, cap| {
         dealloc(ptr as *mut u8, cap, 1);
      })
   };
   clear.inspect(|&clear| CLEAR.set(clear)).is_some()
}

unsafe fn write_answer(
   out: *mut usize,
   ok_tag: Option<usize>,
   done: &Done,
   text: Option<[usize; 3]>,
   free: impl FnOnce(usize, usize),
) -> Option<bool> {
   unsafe {
      let first = out.read_unaligned();
      if ok_tag.map_or(first != FAILED, |ok| first == ok) {
         return None;
      }
      if first == FAILED
         && let Some([cap, old, _]) = peek_string(out as usize + WORD)
         && cap != 0
      {
         free(old, cap);
      }
      if let Some(ok) = ok_tag {
         out.write_unaligned(ok);
      }
      let action = out.add(usize::from(ok_tag.is_some()));
      let (tag, string, clear) = match (done, text) {
         (Done::Ran(_), Some(text)) => (SEND, text, false),
         (Done::Ran(_), None) => (OPENED, [0, 1, 0], true),
         (Done::Refused, _) => (OPENED, [0, 1, 0], false),
      };
      action.write_unaligned(tag);
      for (index, word) in string.into_iter().enumerate() {
         action.add(index + 1).write_unaligned(word);
      }
      if tag == SEND {
         action.add(4).cast::<u8>().write(0);
      }
      Some(clear)
   }
}

fn start(command: &Entry, arguments: Vec<Argument>, channel: String) -> Done {
   let listed = listed(&command.parameters).cloned().collect::<Vec<_>>();
   if let Err(why) = arguments::parse(&listed, Input::Picked(arguments.clone())) {
      toast_later(format!("/{}: {why}", command.name));
      return Done::Refused;
   }
   let command = command.clone();
   let handoff = Arc::new(Handoff {
      hand:  Mutex::new(Hand::Waiting),
      ready: Condvar::new(),
   });
   let theirs = Arc::clone(&handoff);
   let spawned = std::thread::Builder::new()
      .name("velacord-command".to_owned())
      .spawn(move || {
         let name = command.name.clone();
         let done = run(&command, arguments, &channel, |done| theirs.answer(done));
         if let Some(text) = done {
            commands::send_late(&name, text, &channel);
         }
      });
   if let Err(err) = spawned {
      log::error!("built-in commands: {err}");
      return Done::Refused;
   }
   handoff.wait(RUN_WAIT)
}

struct Handoff {
   hand:  Mutex<Hand>,
   ready: Condvar,
}

enum Hand {
   Waiting,
   Answered(Done),
   Gone,
}

impl Handoff {
   fn answer(&self, done: Done) -> bool {
      let mut hand = self.hand.lock().unwrap_or_else(PoisonError::into_inner);
      if !matches!(*hand, Hand::Waiting) {
         return false;
      }
      *hand = Hand::Answered(done);
      drop(hand);
      self.ready.notify_one();
      true
   }

   fn wait(&self, wait: Duration) -> Done {
      let (mut hand, _) = self
         .ready
         .wait_timeout_while(
            self.hand.lock().unwrap_or_else(PoisonError::into_inner),
            wait,
            |hand| matches!(hand, Hand::Waiting),
         )
         .unwrap_or_else(PoisonError::into_inner);
      let taken = std::mem::replace(&mut *hand, Hand::Gone);
      drop(hand);
      match taken {
         Hand::Answered(done) => done,
         Hand::Waiting | Hand::Gone => Done::Ran(None),
      }
   }
}

fn run(
   command: &Entry,
   arguments: Vec<Argument>,
   channel: &str,
   answer: impl Fn(Done) -> bool,
) -> Option<String> {
   let name = &command.name;
   if let Some(why) = wrong_channel(command, &arguments) {
      phoenix_runtime::toast(&format!("/{name}: {why}"));
      answer(Done::Refused);
      return None;
   }
   let files = command
      .parameters
      .iter()
      .filter(|parameter| parameter.kind == ParameterKind::Attachment)
      .cloned()
      .collect::<Vec<_>>();
   let arguments = if files.is_empty() {
      arguments
   } else {
      answer(Done::Ran(None));
      attach(name, &files, arguments)?
   };
   let text = sent(name, commands::run(name, Input::Picked(arguments), channel));
   (!answer(Done::Ran(text.clone()))).then_some(text).flatten()
}

fn sent(name: &str, outcome: Outcome) -> Option<String> {
   match outcome {
      Outcome::Send(text) => Some(text),
      Outcome::Nothing => None,
      Outcome::Unknown => {
         phoenix_runtime::toast(&format!("/{name} is no longer loaded"));
         None
      },
   }
}

fn toast_later(message: String) {
   let shown = std::thread::Builder::new()
      .name("velacord-toast".to_owned())
      .spawn(move || phoenix_runtime::toast(&message));
   if let Err(err) = shown {
      log::error!("built-in commands: {err}");
   }
}

fn wrong_channel(command: &Entry, arguments: &[Argument]) -> Option<String> {
   let files = phoenix_runtime::state()?.files_dir();
   arguments.iter().find_map(|argument| {
      let Value::Channel(id) = argument.value else {
         return None;
      };
      let parameter = command
         .parameters
         .iter()
         .find(|parameter| parameter.name == argument.name)?;
      if parameter.channel_types.is_empty() {
         return None;
      }
      let kind = phoenix_runtime::store::channel_type(&files, id)?;
      (!parameter.channel_types.contains(&kind)).then(|| {
         let wanted = parameter
            .channel_types
            .iter()
            .map(|&kind| channel_kind(kind))
            .collect::<Vec<_>>()
            .join(", ");
         format!(
            "{} takes {wanted}, not {}",
            parameter.name,
            channel_kind(kind)
         )
      })
   })
}

fn channel_kind(kind: u16) -> String {
   let named = match kind {
      0 => "a text channel",
      1 => "a DM",
      2 => "a voice channel",
      3 => "a group DM",
      4 => "a category",
      5 => "an announcement channel",
      10..=12 => "a thread",
      13 => "a stage channel",
      14 => "a directory",
      15 => "a forum",
      16 => "a media channel",
      other => return format!("a channel of type {other}"),
   };
   named.to_owned()
}

const MAX_FILE: u64 = 25 << 20;

fn attach(name: &str, files: &[Parameter], mut arguments: Vec<Argument>) -> Option<Vec<Argument>> {
   for parameter in files {
      let Some(path) = phoenix_ui_desktop::pick_path(&phoenix_ui_desktop::Pick::ANY) else {
         log::info!(
            "/{name}: no file picked for {}, so it did not run",
            parameter.name
         );
         return None;
      };
      match read_file(&path) {
         Ok(file) => {
            arguments.push(Argument {
               name:  parameter.name.clone(),
               value: Value::Attachment(file),
            });
         },
         Err(why) => {
            phoenix_runtime::toast(&format!("/{name}: {why}"));
            return None;
         },
      }
   }
   Some(arguments)
}

fn read_file(path: &std::path::Path) -> Result<Attachment, String> {
   let filename = path
      .file_name()
      .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
   let size = std::fs::metadata(path)
      .map_err(|err| format!("{filename}: {err}"))?
      .len();
   if size > MAX_FILE {
      return Err(format!("{filename} is over {} MB", MAX_FILE >> 20));
   }
   let bytes = std::fs::read(path).map_err(|err| format!("{filename}: {err}"))?;
   Ok(Attachment {
      content_type: content_type(&filename).to_owned(),
      filename,
      bytes,
   })
}

fn content_type(filename: &str) -> &'static str {
   let extension = filename
      .rsplit_once('.')
      .map_or_else(String::new, |(_, extension)| extension.to_ascii_lowercase());
   match extension.as_str() {
      "png" => "image/png",
      "jpg" | "jpeg" => "image/jpeg",
      "gif" => "image/gif",
      "webp" => "image/webp",
      "svg" => "image/svg+xml",
      "mp4" => "video/mp4",
      "webm" => "video/webm",
      "mov" => "video/quicktime",
      "mp3" => "audio/mpeg",
      "ogg" => "audio/ogg",
      "wav" => "audio/wav",
      "txt" | "log" => "text/plain",
      "md" => "text/markdown",
      "csv" => "text/csv",
      "json" => "application/json",
      "pdf" => "application/pdf",
      "zip" => "application/zip",
      _ => "application/octet-stream",
   }
}

#[cfg(any(x86_desktop, arm64_desktop))]
fn drawn_channel() -> Option<u64> {
   crate::composer::input::drawn_channel()
}

#[cfg(not(any(x86_desktop, arm64_desktop)))]
const fn drawn_channel() -> Option<u64> {
   None
}

fn chosen(command: &str, mut arguments: Vec<Argument>) -> Vec<Argument> {
   let offered = OFFERED.lock().unwrap_or_else(PoisonError::into_inner);
   for argument in &mut arguments {
      if let Value::Text(text) = &mut argument.value
         && let Some(value) = offered.as_ref().and_then(|offered| {
            offered.get(&(command.to_owned(), argument.name.clone(), text.clone()))
         })
      {
         text.clone_from(value);
      }
   }
   drop(offered);
   arguments
}

fn arguments(options: usize) -> Vec<Argument> {
   if options == 0 {
      return Vec::new();
   }
   let Some([_, items, len]) = peek::<3>(options) else {
      return Vec::new();
   };
   if items == 0 || len > MAX_OPTIONS {
      return Vec::new();
   }
   (0..len)
      .filter_map(|at| {
         let item = items + at * OPTION_SIZE;
         let name = peek_text(item, 32)?;
         let [tag, payload] = peek::<2>(item + OPTION_VALUE)?;
         let value = match tag {
            INTEGER => Value::Integer((payload as u64).cast_signed()),
            NUMBER => Value::Number(f64::from_bits(payload as u64)),
            BOOLEAN => Value::Boolean(payload & 0xFF != 0),
            USER | MENTIONABLE => Value::User(payload as u64),
            CHANNEL => Value::Channel(payload as u64),
            ROLE => Value::Role(payload as u64),
            cap if cap < INTEGER => Value::Text(peek_text(item + OPTION_VALUE, MAX_TEXT)?),
            _ => return None,
         };
         Some(Argument { name, value })
      })
      .collect()
}

unsafe extern "C" fn runner(
   ui: Word,
   client: Word,
   text: *const u8,
   len: usize,
   draft: Word,
   cx: Word,
) -> Word {
   let orig = orig(&RUNNER);
   CLEAR.set(false);
   let ran = unsafe { orig(ui, client, text, len, draft, cx) };
   if CLEAR.replace(false)
      && let Some(state) = STATE.get()
   {
      unsafe { state.clear.run(ui, draft, cx) };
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
   let orig = orig(&USED);
   let ours = std::panic::catch_unwind(|| {
      STATE
         .get()
         .and_then(|state| unsafe { id_of(state, command) })
         .is_some_and(|id| id.starts_with(ID))
   });
   if matches!(ours, Ok(false)) {
      unsafe { orig(ui, flag, command, location, len, extra) }
   }
}

unsafe extern "C" fn browse(
   out: *mut u8,
   a1: Word,
   a2: Word,
   a3: Word,
   a4: Word,
   a5: Word,
   a6: Word,
) -> *mut u8 {
   let orig = orig(&BROWSE);
   let listed = unsafe { orig(out, a1, a2, a3, a4, a5, a6) };
   if let Some(state) = STATE.get()
      && let Some(sections) = &state.sections
   {
      let split = std::panic::catch_unwind(|| unsafe { split(state, sections, out) });
      if matches!(split, Ok(false) | Err(_)) {
         log::warn!("built-in commands: the Velacord section is not listed");
      }
   }
   listed
}

unsafe fn split(state: &State, sections: &BuiltinSections, vec: *mut u8) -> bool {
   let (Some(alloc), Some(dealloc)) = crate::discord::host_allocator() else {
      return false;
   };
   let (size, stride) = (sections.section_size, state.code.command_size);
   unsafe {
      let Some([cap, items, len]) = peek_string(vec as usize) else {
         return false;
      };
      let items = items as *mut u8;
      let Some(at) =
         (0..len).find(|&at| read_word(items.add(at * size), 0) as u64 == sections.builtin_tag)
      else {
         return true;
      };
      let builtin = items.add(at * size);
      if read_word(builtin, sections.commands_at + 3 * WORD) != NONE {
         return false;
      }
      let commands = builtin.add(sections.commands_at);
      let Some([_, listed, count]) = peek_string(commands as usize) else {
         return false;
      };
      let listed = listed as *mut u8;
      let ours = (0..count)
         .filter(|&index| {
            id_of(state, listed.add(index * stride)).is_some_and(|id| id.starts_with(ID))
         })
         .collect::<Vec<_>>();
      if ours.is_empty() {
         return true;
      }
      let moved = alloc(ours.len() * stride, WORD);
      let Some(name) = host_string(SECTION) else {
         return false;
      };
      if moved.is_null() {
         return false;
      }
      let mut kept = 0;
      let mut taken = 0;
      for index in 0..count {
         let command = listed.add(index * stride);
         if ours.contains(&index) {
            std::ptr::copy_nonoverlapping(command, moved.add(taken * stride), stride);
            taken += 1;
         } else {
            std::ptr::copy(command, listed.add(kept * stride), stride);
            kept += 1;
         }
      }
      write_word(commands, 2 * WORD, kept);
      let grown = if len < cap {
         items
      } else {
         let grown = alloc((len + 1) * size, WORD);
         if grown.is_null() {
            return false;
         }
         std::ptr::copy_nonoverlapping(items, grown, len * size);
         if cap != 0 {
            dealloc(items, cap * size, WORD);
         }
         write_word(vec, 0, len + 1);
         write_word(vec, WORD, grown as usize);
         grown
      };
      let builtin = grown.add(at * size);
      let fresh = builtin.add(size);
      std::ptr::copy(fresh, fresh.add(size), (len - at - 1) * size);
      std::ptr::copy_nonoverlapping(builtin, fresh, size);
      for (index, word) in name.into_iter().enumerate() {
         write_word(fresh, sections.name_at + index * WORD, word);
      }
      fresh.cast::<u64>().write_unaligned(sections.app_tag);
      write_word(fresh, sections.app_id_at, SECTION_APP);
      for (index, word) in [ours.len(), moved as usize, ours.len()]
         .into_iter()
         .enumerate()
      {
         write_word(fresh, sections.commands_at + index * WORD, word);
      }
      write_word(vec, 2 * WORD, len + 1);
   }
   true
}

unsafe fn name(command: *const u8) -> Pair {
   let orig = orig(&NAME);
   let named = unsafe { orig(command) };
   if !named.ptr.is_null() {
      return named;
   }
   let ours = std::panic::catch_unwind(|| {
      let state = STATE.get()?;
      let id = unsafe { id_of(state, command) }?;
      let wanted = id.strip_prefix(ID)?;
      current()?
         .commands
         .iter()
         .find(|(_, command)| command.name == wanted)
         .map(|(_, command)| command.name.as_str())
   });
   match ours {
      Ok(Some(name)) => {
         Pair {
            ptr: name.as_ptr(),
            len: name.len(),
         }
      },
      _ => named,
   }
}

unsafe fn typed(env: *mut u8) -> Pair {
   let orig = orig(&TYPED);
   let listed = unsafe { orig(env) };
   if let Some(state) = STATE.get()
      && let Some(sections) = &state.sections
      && !listed.ptr.is_null()
   {
      let _ = std::panic::catch_unwind(|| {
         for at in 0..listed.len {
            unsafe {
               let item = listed
                  .ptr
                  .add(RC_COUNTS + at * sections.item_size)
                  .cast_mut();
               let label = item.add(state.code.command_size);
               if id_of(state, item).is_some_and(|id| id.starts_with(ID))
                  && peek_string(label as usize).is_some()
               {
                  replace_string(label, SECTION);
               }
            }
         }
      });
   }
   listed
}

#[cfg(test)]
mod tests {
   use super::*;

   fn item(name: &'static str, value: [usize; 3]) -> [usize; 6] {
      [
         name.len(),
         name.as_ptr() as usize,
         name.len(),
         value[0],
         value[1],
         value[2],
      ]
   }

   #[test]
   fn a_pill_value_ends_at_the_next_pill() {
      let options = ["text", "count", "who"];
      let rest = "text:Alpha qq count:5 who:<@1> ";
      assert_eq!(pill_value(rest, "text", options.into_iter()), "Alpha qq");
      assert_eq!(pill_value(rest, "count", options.into_iter()), "5");
      assert_eq!(pill_value(rest, "who", options.into_iter()), "<@1>");
      assert_eq!(pill_value("count:5", "text", options.into_iter()), "");
      assert_eq!(
         pill_value("text:a context:b", "text", options.into_iter()),
         "a context:b"
      );
      assert_eq!(pill_value("text:", "text", options.into_iter()), "");
      assert_eq!(
         pill_value("text:é count:1", "text", options.into_iter()),
         "é"
      );
   }

   #[test]
   fn parsed_options_read_as_their_kinds() {
      let text = "two words";
      let items = [
         item("note", [text.len(), text.as_ptr() as usize, text.len()]),
         item("count", [INTEGER, (-3_isize).cast_unsigned(), 0]),
         item("ratio", [
            NUMBER,
            usize::try_from(1.5_f64.to_bits()).unwrap(),
            0,
         ]),
         item("on", [BOOLEAN, 1, 0]),
         item("who", [USER, 42, 0]),
         item("where", [CHANNEL, 7, 0]),
         item("odd", [INTEGER + 9, 0, 0]),
      ];
      let vec = [items.len(), items.as_ptr() as usize, items.len()];
      let read = arguments(vec.as_ptr() as usize);
      let named = |name: &str, value| {
         Argument {
            name: name.to_owned(),
            value,
         }
      };
      assert_eq!(read, [
         named("note", Value::Text(text.to_owned())),
         named("count", Value::Integer(-3)),
         named("ratio", Value::Number(1.5)),
         named("on", Value::Boolean(true)),
         named("who", Value::User(42)),
         named("where", Value::Channel(7)),
      ]);
      for vec in [[3_usize, 16, 3], [99, 16, 99]] {
         assert_eq!(arguments(vec.as_ptr() as usize), []);
      }
   }

   #[test]
   fn subcommands_list_as_leaves_and_files_stay_off_the_options() {
      use phoenix_runtime::arguments::{
         Subcommand,
         SubcommandKind,
      };
      let file = Parameter {
         name: "file".to_owned(),
         kind: ParameterKind::Attachment,
         required: true,
         ..Parameter::default()
      };
      let note = Parameter {
         name: "note".to_owned(),
         ..Parameter::default()
      };
      let entry = Entry {
         name:        "notes".to_owned(),
         description: String::new(),
         plugin:      "probe".to_owned(),
         parameters:  Vec::new(),
         subcommands: vec![
            Subcommand {
               name:        "add".to_owned(),
               description: "Adds".to_owned(),
               kind:        SubcommandKind::Leaf(vec![file, note]),
            },
            Subcommand {
               name:        "config".to_owned(),
               description: String::new(),
               kind:        SubcommandKind::Group(vec![Subcommand {
                  name:        "show".to_owned(),
                  description: "Shows".to_owned(),
                  kind:        SubcommandKind::Leaf(Vec::new()),
               }]),
            },
         ],
      };
      let leaves = flattened(entry);
      let names = leaves
         .iter()
         .map(|leaf| leaf.name.as_str())
         .collect::<Vec<_>>();
      assert_eq!(names, ["notes add", "notes config show"]);
      let shown = listed(&leaves[0].parameters)
         .map(|parameter| parameter.name.as_str())
         .collect::<Vec<_>>();
      assert_eq!(shown, ["note"]);
   }

   fn failed(error: &'static str) -> [usize; 10] {
      [
         FAILED,
         error.len(),
         error.as_ptr() as usize,
         error.len(),
         0xDEAD,
         0xDEAD,
         0xDEAD,
         0xDEAD,
         0xDEAD,
         0xDEAD,
      ]
   }

   #[test]
   fn answers_replace_the_error_in_either_shape() {
      let text = "hi";
      let host = [text.len(), text.as_ptr() as usize, text.len()];
      let mut freed = Vec::new();
      let mut out = failed("unknown");
      let clear = unsafe {
         write_answer(
            out.as_mut_ptr(),
            None,
            &Done::Ran(None),
            Some(host),
            |ptr, cap| {
               freed.push((ptr, cap));
            },
         )
      };
      assert_eq!(clear, Some(false));
      assert_eq!(freed.len(), 1);
      assert_eq!(&out[..4], &[SEND, host[0], host[1], host[2]]);
      assert_eq!(out[4] & 0xFF, 0);

      let ok = usize::MAX - 1;
      let mut out = [0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0];
      let clear = unsafe {
         write_answer(
            out.as_mut_ptr(),
            Some(ok),
            &Done::Ran(None),
            None,
            |_, _| panic!("nothing to free"),
         )
      };
      assert_eq!(clear, Some(true));
      assert_eq!(&out[..5], &[ok, OPENED, 0, 1, 0]);

      let mut out = failed("unknown");
      let clear =
         unsafe { write_answer(out.as_mut_ptr(), Some(ok), &Done::Refused, None, |_, _| {}) };
      assert_eq!(clear, Some(false));
      assert_eq!(&out[..5], &[ok, OPENED, 0, 1, 0]);

      for (shape, first) in [(None, SEND), (None, OPENED), (Some(ok), ok)] {
         let mut out = [first, 1, 2, 3, 4, 5, 6, 7, 8, 9];
         let before = out;
         let clear = unsafe {
            write_answer(out.as_mut_ptr(), shape, &Done::Ran(None), None, |_, _| {
               panic!("nothing to free")
            })
         };
         assert_eq!(clear, None);
         assert_eq!(out, before);
      }
   }

   #[test]
   fn peeks_read_only_whole_strings() {
      let text = "-12";
      let string = [8, text.as_ptr() as usize, text.len()];
      assert_eq!(
         peek_text(string.as_ptr() as usize, 32).as_deref(),
         Some(text)
      );
      assert_eq!(peek_text(string.as_ptr() as usize, 2), None);
      let broken = [1, text.as_ptr() as usize, text.len()];
      assert_eq!(peek_string(broken.as_ptr() as usize), None);
      assert_eq!(peek::<1>(8), None);
   }

   fn choices() -> BuiltinChoices {
      BuiltinChoices {
         push:            Vec::new(),
         acc_behind:      false,
         options_len_at:  8,
         options_ptr_at:  0x10,
         option_size:     0x128,
         choices_at:      0x50,
         choice_size:     0x60,
         choice_value_at: 0x48,
      }
   }

   #[test]
   fn converted_options_are_found_through_the_accumulator() {
      let choices = choices();
      let options = vec![0usize; 2 * 0x128 / WORD];
      let start = options.as_ptr() as usize;
      let acc = [0usize, 2, start];
      assert_eq!(
         converted(&choices, acc.as_ptr() as usize),
         Some(start + 0x128)
      );
      let closure = [acc.as_ptr() as usize, 0, 0];
      let behind = BuiltinChoices {
         acc_behind: true,
         ..choices.clone()
      };
      assert_eq!(
         converted(&behind, closure.as_ptr() as usize),
         Some(start + 0x128)
      );
      assert_eq!(converted(&choices, closure.as_ptr() as usize), None);
      let empty = [0usize, 0, start];
      assert_eq!(converted(&choices, empty.as_ptr() as usize), None);
   }

   #[test]
   fn choices_are_told_apart_by_their_layout() {
      let choices = choices();
      let mut option = vec![0usize; 0x128 / WORD];
      let at = choices.choices_at / WORD;
      option[at..at + 3].copy_from_slice(&[0, WORD, 0]);
      let ptr = option.as_ptr() as usize;
      assert!(no_choices(&choices, ptr));
      assert!(!has_choices(&choices, ptr));
      let mut listed = [0usize; 0x60 / WORD];
      listed[choices.choice_value_at / WORD] = usize::try_from(CHOICE_INTEGER).unwrap();
      option[at..at + 3].copy_from_slice(&[1, listed.as_ptr() as usize, 1]);
      assert!(has_choices(&choices, option.as_ptr() as usize));
      assert!(!no_choices(&choices, option.as_ptr() as usize));
   }

   #[test]
   fn layouts_that_dont_hold_together_are_refused() {
      use phoenix_sigs::locate::commands::Bound;
      let table = BuiltinTable {
         table:   0,
         count:   17,
         stride:  0x60,
         name_at: 0,
         key_at:  0x10,
         shrug:   0,
         names:   Vec::new(),
         copies:  Vec::new(),
      };
      let callee = Callee {
         func:    0,
         slot_x8: false,
      };
      let code = BuiltinCode {
         collect:      callee,
         convert:      callee,
         matcher:      callee,
         by_id:        callee,
         takes_state:  true,
         command_size: 0x238,
         id_at:        0x190,
         extra_args:   false,
      };
      let run = BuiltinRun {
         execute:     callee,
         runner:      callee,
         clear:       Clear::Direct(0),
         result_size: 0x38,
         ok_tag:      None,
      };
      let bound = |at: usize, size: u8| {
         Bound {
            tag_at:   at,
            tag_size: size,
            value_at: at + usize::from(size),
         }
      };
      let layout = OptionLayout {
         min_value:        bound(0, 8),
         max_value:        bound(0x10, 8),
         min_length:       bound(0x20, 4),
         max_length:       bound(0x28, 4),
         channel_types_at: 0x30,
         choice_number:    0x8000_0000_0000_0001,
      };
      let choices = choices();
      assert_eq!(
         fits(&table, &code, &run, Some(&layout), Some(&choices)),
         Ok(())
      );
      let wrapped = BuiltinRun {
         ok_tag: Some(u64::MAX - 1),
         result_size: ACTION_WORDS * WORD,
         ..run
      };
      assert!(fits(&table, &code, &wrapped, None, None).is_err());
      let grown = BuiltinRun {
         result_size: 0x40,
         ..wrapped
      };
      assert_eq!(fits(&table, &code, &grown, None, None), Ok(()));
      let moved = BuiltinCode {
         id_at: 0x230,
         ..code
      };
      assert!(fits(&table, &moved, &run, None, None).is_err());
      let wide = OptionLayout {
         channel_types_at: 0x120,
         ..layout
      };
      assert!(fits(&table, &code, &run, Some(&wide), Some(&choices)).is_err());
   }

   #[test]
   fn a_late_answer_is_never_lost() {
      let handoff = Handoff {
         hand:  Mutex::new(Hand::Waiting),
         ready: Condvar::new(),
      };
      assert!(matches!(
         handoff.wait(Duration::from_millis(1)),
         Done::Ran(None)
      ));
      assert!(!handoff.answer(Done::Ran(Some("late".to_owned()))));

      let handoff = Arc::new(Handoff {
         hand:  Mutex::new(Hand::Waiting),
         ready: Condvar::new(),
      });
      let theirs = Arc::clone(&handoff);
      let answered = std::thread::spawn(move || theirs.answer(Done::Refused));
      assert!(matches!(
         handoff.wait(Duration::from_secs(5)),
         Done::Refused
      ));
      assert!(answered.join().unwrap());
   }
}
