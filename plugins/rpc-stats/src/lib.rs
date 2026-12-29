use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   ToJson as _,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   presence::{
      self,
      Activity,
      Doing,
   },
   screen,
   store,
};

const DAY_MS: i64 = 86_400_000;
const SETTLE_MS: u32 = 15_000;
const COUNT_KEY: &str = "count";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Sent,
   Show,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "application",
      title = "Application ID",
      about = "From discord.com/developers/applications. Its name becomes the activity name",
      usual = ""
   )]
   application: String,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Count {
   day:   i64,
   today: u64,
   total: u64,
}

thread_local! {
   static COUNT: RefCell<Option<Count>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static PENDING: Flag<bool> = const { Flag::new(false) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

#[expect(
   clippy::cast_possible_wrap,
   reason = "milliseconds since 1970 fit in i64"
)]
fn today() -> i64 {
   let at = app::clock();
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   (at as i64 + offset).div_euclid(DAY_MS)
}

fn with_count<R>(work: impl FnOnce(&mut Count) -> R) -> R {
   COUNT.with_borrow_mut(|cached| {
      let count = cached.get_or_insert_with(|| store::load::<Count>(COUNT_KEY).unwrap_or_default());
      let day = today();
      if count.day != day {
         count.day = day;
         count.today = 0;
      }
      work(count)
   })
}

fn plural(count: u64) -> &'static str {
   if count == 1 { "message" } else { "messages" }
}

fn activity() -> Activity {
   let (today, total) = with_count(|count| (count.today, count.total));
   Activity {
      doing:   Doing::Playing,
      details: Some(format!("Sent {today} {} today", plural(today))),
      state:   Some(format!("{total} {} in total", plural(total))),
      since:   None,
      until:   None,
      picture: None,
      badge:   None,
      links:   Vec::new(),
   }
}

async fn show() {
   let options = Options::load();
   let Some(application) = options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
   else {
      presence::clear().await;
      return;
   };
   if let Err(err) = presence::show(application, activity()).await {
      app::warn(&format!("rpc-stats: {}", err.name()));
      if !WARNED.replace(true) {
         screen::toast(match err {
            Trouble::Invalid => "Discord didn't accept that application ID",
            _ => "Couldn't show your message count",
         });
      }
   }
}

struct RpcStats;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Shows how many messages you sent today as an activity on your profile",
   warning: "Others can see your message count on your profile. Only the count is saved on this PC",
   version: "1.0.1",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for RpcStats {
   async fn start() -> Result<(), String> {
      let mine = Only {
         channel: None,
         guild:   None,
         author:  app::me(),
      };
      HOOKS.set(vec![events::listen(
         Hook::Sent,
         Event::MessageCreate,
         mine,
      )?]);
      app::later(Hook::Show, 0);
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let Some(me) = app::me() else {
         return;
      };
      if payload.author() != Some(me) {
         return;
      }
      let saved = with_count(|count| {
         count.today += 1;
         count.total += 1;
         count.to_json()
      });
      if let Err(err) = store::write(COUNT_KEY, &saved) {
         app::warn(&format!("rpc-stats: saving: {err:?}"));
      }
      if !PENDING.replace(true) {
         app::later(Hook::Show, 1);
      }
   }

   async fn later(_tag: Hook, id: u64) {
      if id == 1 {
         app::sleep(SETTLE_MS).await;
         PENDING.set(false);
      }
      show().await;
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      WARNED.set(false);
      app::later(Hook::Show, 0);
   }
}
