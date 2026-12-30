use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct SendAndForget;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Keeps you in the channel you are reading when you forward a message to one channel or person (Desktop)",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SendAndForget {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::StayAfterForward)
         .needed("Discord can't be kept in the channel after a forward")?;
      Ok(())
   }
}
