use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      copy,
      toast,
   },
};

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "includeEmbeds",
      title = "Include pictures and videos from link previews",
      description = "Also copy the picture or video links of previews under the message",
      default = false
   )]
   include_embeds: bool,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static INCLUDE_EMBEDS: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn include_embeds() -> bool {
   INCLUDE_EMBEDS.with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().include_embeds))
}

fn links(message: &Message) -> Vec<String> {
   let mut found = message
      .attachments()
      .iter()
      .filter_map(|attachment| attachment.url())
      .collect::<Vec<_>>();
   if include_embeds() {
      for embed in message.embeds() {
         for media in [embed.image(), embed.video()].into_iter().flatten() {
            if let Some(url) = media.url()
               && !found.contains(&url)
            {
               found.push(url);
            }
         }
      }
   }
   found
}

struct CopyAttachmentLinks;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Copies the links of every file in a message at once",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyAttachmentLinks {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Copy file links".to_owned(),
            icon:   Some(Icon::Mana("Link".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      !links(message).is_empty()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let found = links(message);
      match found.len() {
         0 => toast("This message has no files to copy"),
         1 => {
            copy(&found[0]);
            toast("File link copied");
         },
         count => {
            copy(&found.join("\n"));
            toast(&format!("{count} file links copied"));
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      INCLUDE_EMBEDS.set(Some(options.include_embeds));
   }
}
