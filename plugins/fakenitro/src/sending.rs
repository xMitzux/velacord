use velacord_sdk::{
   Spot,
   ToJson as _,
   Tree,
   app,
   menus,
   rest::{
      self,
      Method,
   },
   screen,
};

use super::{
   Hook,
   Options,
   SendAs,
   account,
   files,
   library,
   library::{
      Emoji,
      LIBRARY,
      Sender,
      Sticker,
   },
   links,
   swap,
};

#[derive(velacord_sdk::ToJson)]
struct Outgoing {
   content: String,
}

fn sender(guild: Option<u64>, always: bool) -> Sender {
   Sender {
      guild,
      nitro: account::has_nitro(),
      always,
   }
}

fn sender_at(place: Spot, always: bool) -> Sender {
   let home = LIBRARY.with_borrow(|library| library.home_of(place.channel));
   sender(home.or(place.guild), always)
}

const NOTHING_TO_SEE: &str = "\u{2800}";

fn link(name: &str, address: String, options: &Options) -> String {
   if options.use_hyper_links {
      let text = if options.only_picture {
         NOTHING_TO_SEE
      } else {
         &options.hyper_link_text
      };
      links::named_link(text, name, address)
   } else {
      address
   }
}

fn link_of_emoji(emoji: &Emoji, options: &Options) -> String {
   let address = links::emoji_address(emoji, options.emoji_size.name());
   link(&emoji.name, address, options)
}

fn link_of_sticker(id: u64, sticker: &Sticker, options: &Options) -> String {
   let address = links::sticker_address(id, sticker, options.sticker_size.name());
   link(&sticker.name, address, options)
}

fn emoji_picture(emoji: &Emoji, options: &Options) -> files::Picture {
   let ending = if emoji.animated { "gif" } else { "png" };
   files::Picture {
      url:  format!(
         "https://cdn.discordapp.com/emojis/{}.{ending}?size={}",
         emoji.id,
         options.emoji_size.name()
      ),
      name: format!("{}.{ending}", files::safe_name(&emoji.name)),
   }
}

fn sticker_picture(id: u64, sticker: &Sticker, options: &Options) -> files::Picture {
   let ending = if sticker.format == menus::Sticker::GIF {
      "gif"
   } else {
      "png"
   };
   files::Picture {
      url:  format!(
         "https://media.discordapp.net/stickers/{id}.{ending}?size={}",
         options.sticker_size.name()
      ),
      name: format!("{}.{ending}", files::safe_name(&sticker.name)),
   }
}

fn swap_emojis(
   text: &str,
   guild: Option<u64>,
   everything: bool,
   mut fresh: impl FnMut(&Emoji, &Options, (bool, bool)) -> String,
) -> Option<String> {
   let options = Options::load();
   let sender = sender(guild, options.force_fake);
   LIBRARY.with_borrow(|library| {
      swap::swap(text, |hit, gap| {
         let blocked = || library.blocked(hit, sender).filter(|_| everything);
         let emoji = library.picked(hit).or_else(blocked)?;
         Some(fresh(emoji, &options, gap))
      })
   })
}

pub fn turn_emojis_to_links(text: &str, guild: Option<u64>, everything: bool) -> Option<String> {
   swap_emojis(text, guild, everything, |emoji, options, gap| {
      let mut out = String::from(if gap.0 { " " } else { "" });
      out.push_str(&link_of_emoji(emoji, options));
      out.push_str(if gap.1 { " " } else { "" });
      out
   })
}

fn cut_emojis(text: &str, guild: Option<u64>) -> Option<(String, Vec<files::Picture>)> {
   let mut pictures = Vec::new();
   let cut = swap_emojis(text, guild, true, |emoji, options, _| {
      let picture = emoji_picture(emoji, options);
      if !pictures.contains(&picture) {
         pictures.push(picture);
      }
      files::GAP.to_string()
   })?;
   Some((files::close_gaps(&cut), pictures))
}

pub fn send_as_files(
   channel: u64,
   guild: Option<u64>,
   content: &str,
   body: &Tree,
   attached: usize,
) -> bool {
   let Some((text, pictures)) = cut_emojis(content, guild) else {
      return false;
   };
   if pictures.is_empty() || pictures.len() + attached > files::MOST_FILES {
      return false;
   }
   let Some(linked) = turn_emojis_to_links(content, guild, true) else {
      return false;
   };
   let Some(job) = files::queue(files::Job {
      channel,
      json: body.json(false),
      text,
      linked,
      pictures,
   }) else {
      return false;
   };
   app::later(Hook::Outbox, job);
   true
}

fn forget_picks() {
   LIBRARY.with_borrow_mut(library::Library::forget_picks);
}

pub fn before_sending(text: &str) -> Option<String> {
   if Options::load().send_as == SendAs::File || !text.contains(':') {
      return None;
   }
   let linked = turn_emojis_to_links(text, None, false);
   forget_picks();
   linked
}

pub fn change_message(channel: Option<u64>, guild: Option<u64>, is_new: bool, body: &Tree) -> bool {
   let Some(message) = body.messages().into_iter().next() else {
      return false;
   };
   let Some(content) = message.content().filter(|text| text.contains(':')) else {
      return false;
   };
   let guild = LIBRARY
      .with_borrow(|library| library.home_of(channel))
      .or(guild);
   let as_files = is_new
      && Options::load().send_as == SendAs::File
      && channel.is_some_and(|channel| {
         send_as_files(
            channel,
            guild,
            &content,
            body,
            message.list("attachments").len(),
         )
      });
   if !as_files
      && let Some(linked) = turn_emojis_to_links(&content, guild, true)
      && let Err(err) = message.put_text("content", &linked)
   {
      app::warn(&format!("sending your emojis as links: {}", err.name()));
   }
   forget_picks();
   as_files
}

pub fn emoji_was_chosen(id: u64, place: Spot) -> Option<String> {
   let sender = sender_at(place, Options::load().force_fake);
   LIBRARY.with_borrow_mut(|library| library.pick(id, sender))
}

pub fn sticker_was_chosen(id: u64, place: Spot) -> bool {
   let Some(channel) = place.channel else {
      return false;
   };
   let sender = sender_at(place, false);
   let ours = LIBRARY.with_borrow_mut(|library| library.choose_sticker(id, channel, sender));
   if ours {
      app::later(Hook::Sticker, id);
   }
   ours
}

pub async fn post_sticker() {
   let Some((id, channel, sticker)) = LIBRARY.with_borrow_mut(library::Library::next_sticker)
   else {
      return;
   };
   let options = Options::load();
   let name = &sticker.name;
   if options.send_as == SendAs::File {
      match files::send_one(channel, sticker_picture(id, &sticker, &options)).await {
         Ok(()) => return,
         Err(why) => app::note(&format!("sending {name} as a link: {why}")),
      }
   }
   let message = Outgoing {
      content: link_of_sticker(id, &sticker, &options),
   };
   let answer = rest::send(
      Method::Post,
      format!("/channels/{channel}/messages"),
      Some(message.to_json()),
   )
   .await;
   let problem = match answer {
      Ok(response) if (200..300).contains(&response.status) => return,
      Ok(response) => format!("Discord's answer was {}", response.status),
      Err(err) => {
         app::warn(&format!("sending {name}: {}", err.name()));
         "Discord couldn't be reached".to_owned()
      },
   };
   screen::toast(&format!("Couldn't send {name}: {problem}"));
}
