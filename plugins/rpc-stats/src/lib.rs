use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   presence::{
      Activity,
      ActivityKind,
      PresenceError,
      clear_activity,
      show_activity,
   },
   storage,
   ui::toast,
};
use velacord_sdk::Event;

const DAY_MS: i64 = 86_400_000;
const SETTLE_MS: u32 = 15_000;
const COUNT_KEY: &str = "count";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Sent,
   Show,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Its name becomes the activity name",
      default = ""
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
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static PENDING: Flag<bool> = const { Flag::new(false) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

#[expect(clippy::cast_possible_wrap, reason = "milliseconds since 1970 fit in i64")]
fn today() -> i64 {
   let at = now();
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   (at as i64 + offset).div_euclid(DAY_MS)
}

fn with_count<R>(work: impl FnOnce(&mut Count) -> R) -> R {
   COUNT.with_borrow_mut(|cached| {
      let count = cached.get_or_insert_with(|| {
         storage::get(COUNT_KEY)
            .and_then(|text| Count::parse(&text))
            .unwrap_or_default()
      });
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
      kind:        ActivityKind::Playing,
      details:     Some(format!("Sent {today} {} today", plural(today))),
      state:       Some(format!("{total} {} in total", plural(total))),
      started_at:  None,
      ends_at:     None,
      large_image: None,
      large_text:  None,
      small_image: None,
      small_text:  None,
      buttons:     Vec::new(),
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
      clear_activity().await;
      return;
   };
   if let Err(err) = show_activity(application, activity()).await {
      write(Level::Warn, &format!("rpc-stats: {}", err.name()));
      if !WARNED.replace(true) {
         toast(match err {
            PresenceError::BadApplication => "Discord didn't accept that application ID",
            _ => "Couldn't show your message count",
         });
      }
   }
}

struct RpcStats;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, presence],
   description: "Shows how many messages you sent today as an activity on your profile",
   warning: "Others can see your message count on your profile. Only the count is saved on this PC",
   version: "1.0.1",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for RpcStats {
   async fn init() -> Result<(), String> {
      let mine = Filter {
         channel: None,
         guild:   None,
         author:  current_user(),
      };
      HOOKS.set(vec![subscribe(Hook::Sent.into(), Event::MessageCreate.name(), mine)?]);
      defer(Hook::Show.into(), 0);
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let Some(me) = current_user() else {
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
      if let Err(err) = storage::set(COUNT_KEY, &saved) {
         write(Level::Warn, &format!("rpc-stats: saving: {err:?}"));
      }
      if !PENDING.replace(true) {
         defer(Hook::Show.into(), 1);
      }
   }

   async fn deferred(_tag: Hook, id: u64) {
      if id == 1 {
         sleep(SETTLE_MS).await;
         PENDING.set(false);
      }
      show().await;
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      WARNED.set(false);
      defer(Hook::Show.into(), 0);
   }
}
