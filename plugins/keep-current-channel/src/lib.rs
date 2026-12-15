use velacord::plugin::{
   host::{
      current_user,
      defer,
      sleep,
   },
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   storage,
   ui::current_place,
};

const KEY: &str = "previous";
const POLL: u32 = 1_000;
const SIGN_IN_WAIT: u32 = 1_000;
const SETTLE: u32 = 1_500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Previous {
   #[json(default)]
   guild:   Option<u64>,
   #[json(default)]
   channel: Option<u64>,
}

fn saved() -> Option<Previous> {
   storage::get(KEY).and_then(|json| Previous::parse(&json))
}

fn save(previous: Previous) {
   if let Err(err) = storage::set(KEY, &previous.to_json()) {
      write(Level::Warn, &format!("keep-current-channel: not saved: {err:?}"));
   }
}

fn here() -> Previous {
   let place = current_place();
   Previous {
      guild:   place.guild,
      channel: place.channel,
   }
}

fn restore(previous: Previous) {
   let Some(channel) = previous.channel else {
      return;
   };
   if let Err(err) = open_channel(previous.guild, channel) {
      write(Level::Info, &format!("keep-current-channel: {channel} not opened: {err:?}"));
   }
}

struct KeepCurrentChannel;

#[velacord_sdk::plugin(
   grants: [navigation],
   description: "Opens the channel you were in when you closed Discord, instead of the friends list",
   version: "1.0.1",
   warning: "Saves the channel you were last in on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for KeepCurrentChannel {
   async fn init() -> Result<(), String> {
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      while current_user().is_none() {
         sleep(SIGN_IN_WAIT).await;
      }
      sleep(SETTLE).await;
      let mut last = match saved() {
         Some(previous) => {
            restore(previous);
            sleep(SETTLE).await;
            previous
         },
         None => {
            let now = here();
            save(now);
            now
         },
      };
      loop {
         let now = here();
         if now != last {
            save(now);
            last = now;
         }
         sleep(POLL).await;
      }
   }
}
