use velacord_sdk::{
   Message,
   app,
   data::mark,
   menus,
   menus::{
      Menu,
      Row,
   },
   rest,
   rest::Method,
   screen,
};

const TOGGLE: u32 = 1;
const FORBIDDEN: u16 = 403;

async fn toggle(message: &Message) -> Result<&'static str, &'static str> {
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
      return Err("The embeds stayed as they were");
   };
   let flags = message.marks() ^ mark::EMBEDS_HIDDEN;
   let status = match rest::send(
      Method::Patch,
      format!("/channels/{channel}/messages/{id}"),
      Some(format!("{{\"flags\":{}}}", flags)),
   )
   .await
   {
      Ok(response) => response.status,
      Err(err) => {
         app::warn(&format!(
            "unsuppress-embeds: Discord was not reached: {}",
            err.name()
         ));
         return Err("The embeds stayed as they were");
      },
   };
   match status {
      200..=299 if (flags & mark::EMBEDS_HIDDEN != 0) => Ok("Embeds suppressed"),
      200..=299 => Ok("Embeds unsuppressed"),
      FORBIDDEN => Err("The embeds stayed as they were (missing permission)"),
      other => {
         app::warn(&format!("unsuppress-embeds: Discord answered {other}"));
         Err("The embeds stayed as they were")
      },
   }
}

struct UnsuppressEmbeds;

#[velacord_sdk::plugin(
   description: "Hides the preview under a link or brings it back, for everyone in the chat, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for UnsuppressEmbeds {
   async fn start() -> Result<(), String> {
      menus::keep(
         TOGGLE,
         Menu::Message,
         Row::new("Hide or Show the Embeds", "Embed").asking(),
      )?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.marked(mark::EMBEDS_HIDDEN) || !message.list("embeds").is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Ok(told) | Err(told)) = toggle(message).await;
      screen::toast(told);
   }
}
