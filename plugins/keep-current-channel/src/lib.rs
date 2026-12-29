use velacord_sdk::{
   app,
   screen,
   store,
   travel,
};

const KEY: &str = "previous";
const POLL: u32 = 1_000;
const SIGN_IN_WAIT: u32 = 1_000;
const SETTLE: u32 = 1_500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Previous {
   #[json(usual)]
   guild:   Option<u64>,
   #[json(usual)]
   channel: Option<u64>,
}

fn saved() -> Option<Previous> {
   store::load::<Previous>(KEY)
}

fn save(previous: Previous) {
   if let Err(err) = store::save(KEY, &previous) {
      app::warn(&format!("keep-current-channel: not saved: {err:?}"));
   }
}

fn here() -> Previous {
   let place = screen::here();
   Previous {
      guild:   place.guild,
      channel: place.channel,
   }
}

fn restore(previous: Previous) {
   let Some(channel) = previous.channel else {
      return;
   };
   if let Err(err) = travel::to_channel(previous.guild, channel) {
      app::note(&format!(
         "keep-current-channel: {channel} not opened: {err:?}"
      ));
   }
}

struct KeepCurrentChannel;

#[velacord_sdk::plugin(
   description: "Opens the channel you were in when you closed Discord, instead of the friends list",
   version: "1.0.1",
   warning: "Saves the channel you were last in on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for KeepCurrentChannel {
   async fn start() -> Result<(), String> {
      app::later(0u32, 0);
      Ok(())
   }

   async fn later(_tag: u32, _id: u64) {
      while app::me().is_none() {
         app::sleep(SIGN_IN_WAIT).await;
      }
      app::sleep(SETTLE).await;
      let mut last = match saved() {
         Some(previous) => {
            restore(previous);
            app::sleep(SETTLE).await;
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
         app::sleep(POLL).await;
      }
   }
}
