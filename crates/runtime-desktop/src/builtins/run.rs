use std::{
   cell::{
      Cell,
      RefCell,
   },
   path::Path,
   sync::{
      Arc,
      Condvar,
      Mutex,
      PoisonError,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   arguments::{
      Argument,
      ArgumentRule,
      Attachment,
      Input,
      ParameterKind,
      Value,
      parse,
   },
   store,
   toast,
};
use phoenix_ui_desktop::{
   Pick,
   pick_path,
};

use super::{
   listing::shown,
   suggestions,
};
use crate::{
   commands::{
      self,
      Entry,
      Outcome,
   },
   composer::input::drawn_channel,
   host::{
      Heap,
      Parts,
   },
   switches::locked,
};

const PATIENCE: Duration = Duration::from_millis(250);
const SAME_RUN: Duration = Duration::from_secs(2);
const LARGEST_FILE_MB: u64 = 25;

const SEND: usize = 0;
const OPENED: usize = 0xA;
const FAILED: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
   Ran(Option<String>),
   Refused,
}

struct Last {
   submit:  u64,
   command: String,
   at:      Instant,
   done:    Done,
}

thread_local! {
   static CHANNEL: Cell<u64> = const { Cell::new(0) };
   static SUBMIT: Cell<u64> = const { Cell::new(0) };
   static LAST: RefCell<Option<Last>> = const { RefCell::new(None) };
}

pub fn submitted(channel: u64) {
   CHANNEL.set(channel);
   SUBMIT.set(SUBMIT.get().wrapping_add(1));
}

pub fn submitted_in() -> Option<u64> {
   Some(CHANNEL.get()).filter(|&channel| channel != 0)
}

pub fn run(command: &Entry, arguments: Vec<Argument>) -> Done {
   once(&command.name, || start(command, arguments))
}

fn once(command: &str, start: impl FnOnce() -> Done) -> Done {
   let submit = SUBMIT.get();
   let same = |last: &&Last| {
      last.submit == submit && last.command == command && last.at.elapsed() < SAME_RUN
   };
   let before = LAST.with_borrow(|last| last.as_ref().filter(same).map(|last| last.done.clone()));
   before.unwrap_or_else(|| {
      let done = start();
      LAST.set(Some(Last {
         submit,
         command: command.to_owned(),
         at: Instant::now(),
         done: done.clone(),
      }));
      done
   })
}

pub fn meant(command: &str, mut arguments: Vec<Argument>) -> Vec<Argument> {
   for argument in &mut arguments {
      if let Value::Text(text) = &mut argument.value
         && let Some(value) = suggestions::meant(command, &argument.name, text)
      {
         *text = value;
      }
   }
   arguments
}

fn in_background(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
   match thread::Builder::new().name(name.to_owned()).spawn(work) {
      Ok(_) => true,
      Err(err) => {
         log::error!("built-in commands: {err}");
         false
      },
   }
}

fn start(command: &Entry, arguments: Vec<Argument>) -> Done {
   let options = Vec::from_iter(shown(&command.parameters).cloned());
   if let Err(why) = parse(&options, Input::Picked(arguments.clone())) {
      let message = format!("/{}: {why}", command.name);
      in_background("velacord-toast", move || toast(&message));
      return Done::Refused;
   }
   let channel = submitted_in().or_else(drawn_channel);
   let channel = channel.map_or_else(String::new, |channel| channel.to_string());
   let command = command.clone();
   let answer = Arc::new(Answer::default());
   let given = Arc::clone(&answer);
   let started = in_background("velacord-command", move || {
      let late = work((&command, &channel), arguments, |done| given.give(done));
      if let Some(text) = late {
         commands::send_late(&command.name, text, &channel);
      }
   });
   if started {
      answer.wait(PATIENCE)
   } else {
      Done::Refused
   }
}

#[derive(Default)]
enum Hand {
   #[default]
   Empty,
   Full(Done),
   Closed,
}

#[derive(Default)]
struct Answer {
   hand:  Mutex<Hand>,
   given: Condvar,
}

impl Answer {
   fn give(&self, done: Done) -> bool {
      let mut hand = locked(&self.hand);
      let open = matches!(*hand, Hand::Empty);
      if open {
         *hand = Hand::Full(done);
         self.given.notify_one();
      }
      open
   }

   fn wait(&self, patience: Duration) -> Done {
      let empty = |hand: &mut Hand| matches!(hand, Hand::Empty);
      let waited = self
         .given
         .wait_timeout_while(locked(&self.hand), patience, empty);
      let (mut hand, _) = waited.unwrap_or_else(PoisonError::into_inner);
      match std::mem::replace(&mut *hand, Hand::Closed) {
         Hand::Full(done) => done,
         Hand::Empty | Hand::Closed => Done::Ran(None),
      }
   }
}

fn work(
   (command, channel): (&Entry, &str),
   mut arguments: Vec<Argument>,
   answer: impl Fn(Done) -> bool,
) -> Option<String> {
   let name = &command.name;
   if let Some(why) = channel_refused(command, &arguments) {
      toast(&format!("/{name}: {why}"));
      answer(Done::Refused);
      return None;
   }
   let is_file = |parameter: &&ArgumentRule| parameter.kind == ParameterKind::Attachment;
   for (at, file) in command.parameters.iter().filter(is_file).enumerate() {
      if at == 0 {
         answer(Done::Ran(None));
      }
      arguments.push(picked_file(name, file)?);
   }
   let text = match commands::run(name, Input::Picked(arguments), channel) {
      Outcome::Send(text) => Some(text),
      Outcome::Nothing => None,
      Outcome::Unknown => {
         toast(&format!("/{name} is no longer loaded"));
         None
      },
   };
   let in_time = answer(Done::Ran(text.clone()));
   text.filter(|_| !in_time)
}

fn channel_refused(command: &Entry, arguments: &[Argument]) -> Option<String> {
   let files = phoenix_runtime::state()?.files_dir();
   arguments.iter().find_map(|argument| {
      let Value::Channel(id) = argument.value else {
         return None;
      };
      let mut parameters = command.parameters.iter();
      let parameter = parameters.find(|parameter| parameter.name == argument.name)?;
      let wanted = &parameter.channel_types;
      if wanted.is_empty() {
         return None;
      }
      let kind = store::channel_type(&files, id)?;
      (!wanted.contains(&kind)).then(|| not_wanted(&parameter.name, wanted, kind))
   })
}

fn not_wanted(option: &str, wanted: &[u16], kind: u16) -> String {
   let wanted = Vec::from_iter(wanted.iter().copied().map(channel_words)).join(", ");
   format!("{option} takes {wanted}, not {}", channel_words(kind))
}

fn channel_words(kind: u16) -> String {
   const THREAD: &str = "a thread";
   const KNOWN: [&str; 17] = [
      "a text channel",
      "a DM",
      "a voice channel",
      "a group DM",
      "a category",
      "an announcement channel",
      "",
      "",
      "",
      "",
      THREAD,
      THREAD,
      THREAD,
      "a stage channel",
      "a directory",
      "a forum",
      "a media channel",
   ];

   let known = KNOWN
      .get(usize::from(kind))
      .filter(|words| !words.is_empty());
   known.map_or_else(
      || format!("a channel of type {kind}"),
      |&words| words.to_owned(),
   )
}

fn picked_file(command: &str, option: &ArgumentRule) -> Option<Argument> {
   let name = option.name.clone();
   let Some(path) = pick_path(&Pick::ANY) else {
      log::info!("/{command}: no file picked for {name}, so it did not run");
      return None;
   };
   match read(&path) {
      Ok(file) => {
         Some(Argument {
            name,
            value: Value::Attachment(file),
         })
      },
      Err(why) => {
         toast(&format!("/{command}: {why}"));
         None
      },
   }
}

fn read(path: &Path) -> Result<Attachment, String> {
   let filename = path.file_name().unwrap_or_default().to_string_lossy();
   let failed = |err: std::io::Error| format!("{filename}: {err}");
   if path.metadata().map_err(failed)?.len() > LARGEST_FILE_MB << 20 {
      return Err(format!("{filename} is over {LARGEST_FILE_MB} MB"));
   }
   Ok(Attachment {
      bytes:        std::fs::read(path).map_err(failed)?,
      content_type: content_type(&filename),
      filename:     filename.into_owned(),
   })
}

const CONTENT_TYPES: [(&str, &[&str]); 5] = [
   ("image", &[
      "png",
      "jpeg=jpg",
      "jpeg",
      "gif",
      "webp",
      "svg+xml=svg",
   ]),
   ("video", &["mp4", "webm", "quicktime=mov"]),
   ("audio", &["mpeg=mp3", "ogg", "wav"]),
   ("text", &["plain=txt", "plain=log", "markdown=md", "csv"]),
   ("application", &["json", "pdf", "zip"]),
];

fn content_type(filename: &str) -> String {
   let ending = Path::new(filename).extension().unwrap_or_default();
   CONTENT_TYPES
      .iter()
      .flat_map(|(group, kinds)| kinds.iter().map(move |kind| (group, kind)))
      .find_map(|(group, kind)| {
         let (kind, known) = kind.split_once('=').unwrap_or((kind, kind));
         ending
            .eq_ignore_ascii_case(known)
            .then(|| format!("{group}/{kind}"))
      })
      .unwrap_or_else(|| "application/octet-stream".to_owned())
}

pub unsafe fn answer(heap: Heap, out: *mut u8, ok_tag: Option<usize>, done: &Done) -> Option<bool> {
   let text = match done {
      Done::Ran(Some(text)) if !text.is_empty() => heap.text(text),
      _ => None,
   };
   unsafe {
      let clears = write(heap, out.cast(), ok_tag, done, text);
      if clears.is_none()
         && let Some(unused) = text
      {
         heap.free_text(unused);
      }
      clears
   }
}

unsafe fn write(
   heap: Heap,
   out: *mut usize,
   ok_tag: Option<usize>,
   done: &Done,
   text: Option<Parts>,
) -> Option<bool> {
   let first = unsafe { out.read_unaligned() };
   let failed = ok_tag.map_or(first == FAILED, |ok| first != ok);
   if !failed {
      return None;
   }
   unsafe {
      if first == FAILED
         && let Some(error) = Parts::peek(out.add(1).expose_provenance())
      {
         heap.free_text(error);
      }
      let action = match ok_tag {
         Some(ok) => {
            out.write_unaligned(ok);
            out.add(1)
         },
         None => out,
      };
      if let Some(text) = text {
         action.write_unaligned(SEND);
         text.write(action.add(1).cast());
         action.add(4).cast::<u8>().write(0);
         return Some(false);
      }
      action.write_unaligned(OPENED);
      Parts::empty(1).write(action.add(1).cast());
      Some(*done != Done::Refused)
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::host::tests::{
      heap,
      open_bytes,
   };

   #[test]
   fn a_late_answer_is_never_lost() {
      let answer = Answer::default();
      let nothing = answer.wait(Duration::from_millis(1));
      assert_eq!(nothing, Done::Ran(None));
      assert!(!answer.give(Done::Ran(Some("late".to_owned()))));
   }

   #[test]
   fn an_answer_in_time_is_taken_once() {
      let answer = Arc::new(Answer::default());
      let given = Arc::clone(&answer);
      let thread = thread::spawn(move || {
         let first = given.give(Done::Refused);
         (first, given.give(Done::Ran(None)))
      });
      assert_eq!(answer.wait(Duration::from_secs(5)), Done::Refused);
      assert_eq!(thread.join().unwrap(), (true, false));
   }

   #[test]
   fn one_submit_runs_a_command_once() {
      let runs = Cell::new(0);
      let run = |command| {
         once(command, || {
            runs.set(runs.get() + 1);
            Done::Ran(Some(runs.get().to_string()))
         })
      };
      submitted(5);
      assert_eq!(submitted_in(), Some(5));
      assert_eq!(run("a"), run("a"));
      assert_eq!(runs.get(), 1);
      submitted(0);
      assert_eq!(submitted_in(), None);
      run("a");
      run("b");
      assert_eq!(runs.get(), 3);
   }

   #[test]
   fn files_are_named_by_their_ending() {
      for (name, kind) in [
         ("a.PNG", "image/png"),
         ("a.b.jpg", "image/jpeg"),
         ("a.jpeg", "image/jpeg"),
         ("a.svg", "image/svg+xml"),
         ("a.mov", "video/quicktime"),
         ("a.mp3", "audio/mpeg"),
         ("a.log", "text/plain"),
         ("a.md", "text/markdown"),
         ("a.json", "application/json"),
         ("a.exe", "application/octet-stream"),
         ("png", "application/octet-stream"),
         ("", "application/octet-stream"),
      ] {
         assert_eq!(content_type(name), kind, "{name}");
      }
   }

   #[test]
   fn a_wrong_channel_is_explained() {
      assert_eq!(
         not_wanted("where", &[0, 15], 2),
         "where takes a text channel, a forum, not a voice channel"
      );
      assert_eq!(channel_words(11), "a thread");
      assert_eq!(channel_words(13), "a stage channel");
      assert_eq!(channel_words(16), "a media channel");
      for unknown in [6, 9, 17, 99] {
         assert_eq!(
            channel_words(unknown),
            format!("a channel of type {unknown}")
         );
      }
   }

   fn failed() -> [usize; 10] {
      let error = heap().text("unknown").unwrap();
      let mut out = [0xDEAD; 10];
      out[..4].copy_from_slice(&[FAILED, error.cap, error.ptr, error.len]);
      out
   }

   fn answered(
      out: &mut [usize; 10],
      ok_tag: Option<usize>,
      done: &Done,
      text: Option<Parts>,
   ) -> Option<bool> {
      unsafe { write(heap(), out.as_mut_ptr(), ok_tag, done, text) }
   }

   #[test]
   fn a_text_replaces_the_error() {
      let mut out = failed();
      let text = heap().text("hi").unwrap();
      let ran = Done::Ran(Some("hi".to_owned()));
      assert_eq!(answered(&mut out, None, &ran, Some(text)), Some(false));
      assert_eq!(out[..4], [SEND, text.cap, text.ptr, text.len]);
      assert_eq!(out[4], 0xDE00);
      assert_eq!(out[5..], [0xDEAD; 5]);
      assert_eq!(open_bytes(), 2);
      unsafe { heap().free_text(text) };
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn an_answer_without_text_opens_nothing() {
      let ok = usize::MAX - 1;
      let mut out = failed();
      assert_eq!(
         answered(&mut out, Some(ok), &Done::Refused, None),
         Some(false)
      );
      assert_eq!(out[..5], [ok, OPENED, 0, 1, 0]);
      assert_eq!(open_bytes(), 0);
      let mut out = [0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0];
      assert_eq!(
         answered(&mut out, Some(ok), &Done::Ran(None), None),
         Some(true)
      );
      assert_eq!(out, [ok, OPENED, 0, 1, 0, 0, 0, 0, 0, 0]);
   }

   #[test]
   fn what_discord_answered_itself_stays() {
      let ok = usize::MAX - 1;
      for (ok_tag, first) in [(None, SEND), (None, OPENED), (Some(ok), ok)] {
         let before = [first, 1, 2, 3, 4, 5, 6, 7, 8, 9];
         let mut out = before;
         assert_eq!(answered(&mut out, ok_tag, &Done::Ran(None), None), None);
         assert_eq!(out, before);
      }
   }
}
