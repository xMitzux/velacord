mod cache;
mod clock;
mod opts;
mod page;
mod voice;
use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Spot,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options,
   screen::{
      self,
      Note,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const HOOK_VOICE: u32 = 1;
const COMMAND: u32 = 2;
const PAGE_ROOT: u32 = 10;
const CLEAR: u32 = 11;
const KEY: &str = "recaps";
const KEEP: usize = 30;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Recap {
   at:    u64,
   title: String,
   body:  String,
}

struct Session {
   channel:   u64,
   guild:     Option<u64>,
   started:   u64,
   muted_at:  Option<u64>,
   muted_ms:  u64,
   present:   HashMap<u64, u64>,
   together:  HashMap<u64, u64>,
   streamers: HashSet<u64>,
   peak:      usize,
   suspended: bool,
}

#[derive(Clone, Copy)]
struct Options {
   minimum_ms: u64,
   system:     bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   command: Option<Command>,
   session: Option<Session>,
   options: Option<Options>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      minimum_ms: opts::count("minimum", 5) * 60_000,
      system:     opts::flag("system", true),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| *state.options.get_or_insert_with(load_options))
}

fn start(voice: voice::Voice, me: u64) -> Session {
   let at = app::clock();
   let present = voice::in_channel(voice.channel)
      .into_iter()
      .filter(|(user, _)| *user != me)
      .map(|(user, _)| (user, at))
      .collect::<HashMap<_, _>>();
   let streamers = voice::in_channel(voice.channel)
      .into_iter()
      .filter(|(user, state)| *user != me && state.stream)
      .map(|(user, _)| user)
      .collect();
   Session {
      channel: voice.channel,
      guild: voice.guild,
      started: at,
      muted_at: (voice.mute || voice.deaf).then_some(at),
      muted_ms: 0,
      peak: present.len() + 1,
      present,
      together: HashMap::new(),
      streamers,
      suspended: false,
   }
}

fn close_person(session: &mut Session, user: u64, at: u64) {
   if let Some(since) = session.present.remove(&user) {
      *session.together.entry(user).or_default() += at.saturating_sub(since);
   }
}

async fn finish(mut session: Session) {
   let at = app::clock();
   let people = session.present.keys().copied().collect::<Vec<_>>();
   for user in people {
      close_person(&mut session, user, at);
   }
   if let Some(since) = session.muted_at.take() {
      session.muted_ms += at.saturating_sub(since);
   }
   let length = at.saturating_sub(session.started);
   let options = options();
   if length < options.minimum_ms {
      return;
   }
   let place = cache::place_label(session.channel, session.guild).await;
   let mut ranked = session
      .together
      .into_iter()
      .filter(|(_, ms)| *ms >= 60_000)
      .collect::<Vec<_>>();
   ranked.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
   let mut with = Vec::new();
   for (user, ms) in ranked.iter().take(3) {
      with.push(format!(
         "{} ({})",
         cache::user_name(*user).await,
         clock::span(*ms)
      ));
   }
   let mut lines = Vec::new();
   if with.is_empty() {
      lines.push("You were on your own most of the time.".to_owned());
   } else {
      let others = ranked.len().saturating_sub(3);
      let mut line = format!("With {}", with.join(", "));
      if others > 0 {
         line.push_str(&format!(
            " and {}",
            cache::plural(others as u64, "other", "others")
         ));
      }
      line.push('.');
      lines.push(line);
   }
   let muted_share = session.muted_ms * 100 / length.max(1);
   if muted_share > 0 {
      lines.push(format!("You were muted {muted_share}% of the time."));
   }
   if session.peak > 1 {
      lines.push(format!("Up to {} people at once.", session.peak));
   }
   if !session.streamers.is_empty() {
      lines.push(format!(
         "{} went live.",
         cache::plural(session.streamers.len() as u64, "person", "people")
      ));
   }
   let recap = Recap {
      at,
      title: format!("{} in {place}", clock::span(length)),
      body: lines.join(" "),
   };
   if options.system {
      screen::notify(&Note::new(
         &format!("Call recap: {}", recap.title),
         &recap.body,
      ));
   } else {
      screen::toast(&format!("Call recap: {}. {}", recap.title, recap.body));
   }
   let mut saved = load_recaps();
   saved.insert(0, recap);
   saved.truncate(KEEP);
   if let Err(err) = store::save(KEY, &saved) {
      app::warn(&format!("saving call recaps: {}", err.name()));
   }
   if page::is_open() {
      page::fill(build());
   }
}

fn load_recaps() -> Vec<Recap> {
   store::load::<Vec<Recap>>(KEY).unwrap_or_default()
}

async fn on_change(change: voice::Change, me: u64) {
   let at = app::clock();
   if change.user == me {
      let ended = STATE.with_borrow_mut(|state| {
         let session = state.session.as_mut()?;
         match change.after {
            Some(after) if after.channel == session.channel => {
               session.suspended = false;
               let muted = after.mute || after.deaf;
               match (session.muted_at, muted) {
                  (None, true) => session.muted_at = Some(at),
                  (Some(since), false) => {
                     session.muted_ms += at.saturating_sub(since);
                     session.muted_at = None;
                  },
                  _ => {},
               }
               None
            },
            None if change.seeding => {
               session.suspended = true;
               None
            },
            _ => state.session.take(),
         }
      });
      if let Some(ended) = ended {
         finish(ended).await;
      }
      if let Some(after) = change.after {
         STATE.with_borrow_mut(|state| {
            if state.session.is_none() {
               state.session = Some(start(after, me));
            }
         });
      }
      return;
   }
   STATE.with_borrow_mut(|state| {
      let Some(session) = state.session.as_mut() else {
         return;
      };
      if change.left() == Some(session.channel) {
         close_person(session, change.user, at);
      }
      if change.joined() == Some(session.channel) {
         session.present.insert(change.user, at);
      }
      if change
         .after
         .is_some_and(|after| after.stream && after.channel == session.channel)
      {
         session.streamers.insert(change.user);
      }
      session.peak = session.peak.max(voice::count_in(session.channel));
   });
}

fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let recaps = load_recaps();
   if recaps.is_empty() {
      build::add(
         &column,
         build::text(
            "No recaps yet. Leave a call that lasted a few minutes and it shows up here.",
            Lettering::Quiet,
         ),
      );
      return Some(column);
   }
   for recap in &recaps {
      let card = build::card(Some(&recap.title), Some(VIOLET))?;
      build::add(&card, build::text(&recap.body, Lettering::Normal));
      build::add(
         &card,
         build::text(&clock::stamp(recap.at), Lettering::Quiet),
      );
      column.put(&card, None);
   }
   build::add(
      &column,
      build::button(CLEAR, "Delete all recaps", ButtonLook::Danger),
   );
   Some(column)
}

fn open() {
   if page::open("Call recaps", PAGE_ROOT) {
      page::fill(build());
   }
}

struct CallRecap;

#[velacord_sdk::plugin(
   description: "After you leave a voice channel or call, tells you how long it lasted, who you spent the most time with and how long you were muted, with past recaps on /callrecaps",
   warning: "Saves your last 30 call recaps on this PC, with the names of the people you were with and the times",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CallRecap {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::picker(
            "minimum",
            "Only for calls longer than",
            "Short visits don't get a recap",
            &[
               ("1", "1 minute"),
               ("5", "5 minutes"),
               ("15", "15 minutes"),
               ("30", "30 minutes"),
            ],
            "5",
         ),
         opts::switch(
            "system",
            "System notification",
            "Show the recap as a system notification. When off, it shows as a short message inside Discord",
            true,
         ),
         opts::button("open", "Show past recaps", "Lists your last 30 call recaps"),
      ]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "callrecaps",
         "See recaps of your last calls",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /callrecaps: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.options = Some(load_options());
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let Some(me) = app::me() else {
         return;
      };
      for change in voice::handle(&payload.name.clone(), payload) {
         on_change(change, me).await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = Some(load_options()));
   }

   async fn pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (CLEAR, Touch::Pressed) => {
            store::forget(KEY);
            screen::toast("All call recaps deleted");
            page::fill(build());
         },
         _ => {},
      }
   }
}
