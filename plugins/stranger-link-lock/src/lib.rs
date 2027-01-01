mod friends;

use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   app,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   links,
   menus,
   menus::{
      Menu,
      Row,
   },
   names,
   recent::Recent,
   screen,
   store,
};

const TRUSTED: &str = "trusted";
const MOST_KEPT: usize = 3000;
const NOTE: &str =
   "\n-# Links locked because this person isn't your friend. Unlock them from the message menu";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Unlock,
   Trust,
}

velacord_sdk::options! {
   groups = switch(on),
      "Also in group chats",
      "Lock links from non-friends in group chats too, not only in direct messages";

   note = switch(on),
      "Explain under the message",
      "Add a small line under a message whose links were locked";
}

velacord_sdk::memory! {
   LOCKED: Recent<(u64, String)> = Recent::at_least(MOST_KEPT);
   OPEN_FOR: BTreeSet<u64>;
}

fn trust(author: u64) {
   OPEN_FOR.with_borrow_mut(|people| {
      people.insert(author);
      let list = people.iter().map(u64::to_string).collect::<Vec<_>>();
      store::keep(TRUSTED, &list);
   });
}

fn masked_start(text: &str, link_start: usize) -> Option<usize> {
   let before = &text[..link_start];
   if !before.ends_with("](") {
      return None;
   }
   let open = before[..before.len() - 2].rfind('[')?;
   (!before[open..before.len() - 2].contains(']')).then_some(open)
}

fn lock(text: &str) -> Option<String> {
   let found = links::find(text);
   if found.is_empty() {
      return None;
   }
   let mut out = String::with_capacity(text.len() + 16);
   let mut last = 0;
   for link in &found {
      if link.place.start < last || link.url.contains('`') {
         continue;
      }
      if let Some(open) = masked_start(text, link.place.start).filter(|open| *open >= last) {
         let label = &text[open + 1..link.place.start - 2];
         let close = if text[link.place.end..].starts_with(')') {
            link.place.end + 1
         } else {
            link.place.end
         };
         out.push_str(&text[last..open]);
         out.push_str(&format!("{label} (`{}`)", link.url));
         last = close;
         continue;
      }
      let (start, end) =
         if text[..link.place.start].ends_with('<') && text[link.place.end..].starts_with('>') {
            (link.place.start - 1, link.place.end + 1)
         } else {
            (link.place.start, link.place.end)
         };
      if start < last {
         continue;
      }
      out.push_str(&text[last..start]);
      out.push('`');
      out.push_str(&link.url);
      out.push('`');
      last = end;
   }
   out.push_str(&text[last..]);
   (out != text).then_some(out)
}

fn stranger_message(json: &Tree, groups: bool) -> Option<(u64, u64)> {
   if json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
   {
      return None;
   }
   if !groups && json.whole("channel_type") == Some(names::GROUP_CHAT) {
      return None;
   }
   let author = json.author()?;
   if Some(author) == app::me() || !friends::loaded() || friends::is_friend(author) {
      return None;
   }
   if OPEN_FOR.with_borrow(|people| people.contains(&author)) {
      return None;
   }
   Some((json.id("id")?, author))
}

fn restore(message: &Message, id: u64) -> bool {
   let Some((_, original)) = LOCKED.with_borrow(|locked| locked.get(id).cloned()) else {
      return false;
   };
   let restored = message
      .copy()
      .ok_or_else(|| "this message can't be copied".to_owned())
      .and_then(|copy| {
         copy
            .put_text("content", &original)
            .map_err(|err| format!("{err:?}"))?;
         events::feed(Event::MessageUpdate, &copy.json(false)).map_err(|err| format!("{err:?}"))
      });
   match restored {
      Ok(()) => {
         LOCKED.with_borrow_mut(|locked| locked.forget(id));
         true
      },
      Err(err) => {
         app::warn(&format!("stranger-link-lock: unlocking: {err}"));
         false
      },
   }
}

fn row(label: &str, icon: &str) -> Row {
   Row::new(label, icon).asking()
}

struct StrangerLinkLock;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Makes links in DMs from people who aren't your friends unclickable until you unlock them, so a quick tap can't open a scam page",
   warning: "Saves the IDs of the people whose links you unlocked, up to 3000, on this PC. Nothing is sent anywhere",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerLinkLock {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Messages, Event::MessageCreate, all).hold()?;
      events::listen_first(Hook::Messages, Event::MessageUpdate, all).hold()?;
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      menus::add(Hook::Unlock, Menu::Message, &row("Unlock links", "Link")).hold()?;
      menus::add(
         Hook::Trust,
         Menu::Message,
         &row("Always trust their links", "Unblocked"),
      )
      .hold()?;
      let trusted = store::load::<Tree>(TRUSTED);
      OPEN_FOR.set(trusted.into_iter().flat_map(|list| list.ids("")).collect());
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let json = payload;
      let options = Options::load();
      let Some((id, author)) = stranger_message(&json, options.groups) else {
         return true;
      };
      let Some(content) = json.text("content") else {
         return true;
      };
      let Some(mut locked) = lock(&content) else {
         return true;
      };
      if options.note {
         locked.push_str(NOTE);
      }
      if payload.put_text("content", &locked).is_ok() {
         LOCKED.with_borrow_mut(|locked| locked.keep(id, (author, content)));
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Relations {
         friends::handle(&payload.name, payload);
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .id("id")
         .is_some_and(|id| LOCKED.with_borrow(|locked| locked.has(id)))
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         return;
      };
      if tag == Hook::Trust {
         if let Some(author) = LOCKED.with_borrow(|locked| Some(locked.get(id)?.0)) {
            trust(author);
         }
      }
      if restore(message, id) {
         screen::toast(if tag == Hook::Trust {
            "Links unlocked. Their links stay clickable from now on"
         } else {
            "Links unlocked"
         });
      } else {
         screen::toast("Couldn't unlock these links");
      }
   }

   async fn account(_user: u64) {
      friends::load().await;
   }
}
