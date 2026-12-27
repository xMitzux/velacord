use super::{
   Hook,
   Options,
   SendAs,
   ToJson as _,
   account,
   files,
   library::{
      self,
      Emoji,
      LIBRARY,
      Sender,
      Sticker,
   },
   links,
   swap,
   velacord::plugin::{
      discord_write::{
         Write,
         WriteMethod,
         send,
      },
      entities::{
         Body,
         StickerFormat,
      },
      host::defer,
      log::{
         Level,
         write,
      },
      types::Place,
      ui::toast,
   },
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

fn sender_at(place: Place, always: bool) -> Sender {
   let home = LIBRARY.with_borrow(|library| library.home_of(place.channel));
   sender(home.or(place.guild), always)
}

const NOTHING_TO_SEE: &str = "\u{2800}";

fn link(name: &str, address: String, options: &Options) -> String {
   if options.use_hyper_links {
      let text = if options.only_picture { NOTHING_TO_SEE } else { &options.hyper_link_text };
      links::named_link(text, name, address)
   } else {
      address
   }
}

fn emoji_link(emoji: &Emoji, options: &Options) -> String {
   let address = links::emoji_address(emoji, options.emoji_size.as_str());
   link(&emoji.name, address, options)
}

fn sticker_link(id: u64, sticker: &Sticker, options: &Options) -> String {
   let address = links::sticker_address(id, sticker, options.sticker_size.as_str());
   link(&sticker.name, address, options)
}

fn emoji_picture(emoji: &Emoji, options: &Options) -> files::Picture {
   let ending = if emoji.animated { "gif" } else { "png" };
   files::Picture {
      url:  format!(
         "https://cdn.discordapp.com/emojis/{}.{ending}?size={}",
         emoji.id,
         options.emoji_size.as_str()
      ),
      name: format!("{}.{ending}", files::safe_name(&emoji.name)),
   }
}

fn sticker_picture(id: u64, sticker: &Sticker, options: &Options) -> files::Picture {
   let ending = if matches!(sticker.format, StickerFormat::Gif) {
      "gif"
   } else {
      "png"
   };
   files::Picture {
      url:  format!(
         "https://media.discordapp.net/stickers/{id}.{ending}?size={}",
         options.sticker_size.as_str()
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

pub fn link_emojis(text: &str, guild: Option<u64>, everything: bool) -> Option<String> {
   swap_emojis(text, guild, everything, |emoji, options, gap| {
      let mut out = String::from(if gap.0 { " " } else { "" });
      out.push_str(&emoji_link(emoji, options));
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
   body: &Body,
   attached: usize,
) -> bool {
   let Some((text, pictures)) = cut_emojis(content, guild) else {
      return false;
   };
   if pictures.is_empty() || pictures.len() + attached > files::MOST_FILES {
      return false;
   }
   let (Some(json), Some(linked)) = (body.text(), link_emojis(content, guild, true)) else {
      return false;
   };
   let Some(job) = files::queue(files::Job {
      channel,
      json,
      text,
      linked,
      pictures,
   }) else {
      return false;
   };
   defer(Hook::Outbox.into(), job);
   true
}

fn forget_picks() {
   LIBRARY.with_borrow_mut(library::Library::forget_picks);
}

pub fn before_sending(text: &str) -> Option<String> {
   if Options::load().send_as == SendAs::File || !text.contains(':') {
      return None;
   }
   let linked = link_emojis(text, None, false);
   forget_picks();
   linked
}

pub fn change_message(channel: Option<u64>, guild: Option<u64>, is_new: bool, body: &Body) -> bool {
   let Some(message) = body.messages().into_iter().next() else {
      return false;
   };
   let Some(content) = message.content().filter(|text| text.contains(':')) else {
      return false;
   };
   let guild = LIBRARY.with_borrow(|library| library.home_of(channel)).or(guild);
   let as_files = is_new
      && Options::load().send_as == SendAs::File
      && channel.is_some_and(|channel| {
         send_as_files(channel, guild, &content, body, message.attachments().len())
      });
   if !as_files
      && let Some(linked) = link_emojis(&content, guild, true)
      && let Err(err) = message.set_content(&linked)
   {
      write(Level::Warn, &format!("sending your emojis as links: {}", err.name()));
   }
   forget_picks();
   as_files
}

pub fn emoji_picked(id: u64, place: Place) -> Option<String> {
   let sender = sender_at(place, Options::load().force_fake);
   LIBRARY.with_borrow_mut(|library| library.pick(id, sender))
}

pub fn sticker_picked(id: u64, place: Place) -> bool {
   let Some(channel) = place.channel else {
      return false;
   };
   let sender = sender_at(place, false);
   let ours = LIBRARY.with_borrow_mut(|library| library.pick_sticker(id, channel, sender));
   if ours {
      defer(Hook::Sticker.into(), id);
   }
   ours
}

pub async fn send_sticker() {
   let Some((id, channel, sticker)) = LIBRARY.with_borrow_mut(library::Library::next_sticker) else {
      return;
   };
   let options = Options::load();
   let name = &sticker.name;
   if options.send_as == SendAs::File {
      match files::send_one(channel, sticker_picture(id, &sticker, &options)).await {
         Ok(()) => return,
         Err(why) => write(Level::Info, &format!("sending {name} as a link: {why}")),
      }
   }
   let message = Outgoing {
      content: sticker_link(id, &sticker, &options),
   };
   let answer = send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel}/messages"),
      body:   Some(message.to_json()),
   })
   .await;
   let problem = match answer {
      Ok(response) if (200..300).contains(&response.status) => return,
      Ok(response) => format!("Discord answered {}", response.status),
      Err(err) => {
         write(Level::Warn, &format!("sending {name}: {}", err.name()));
         "Discord couldn't be reached".to_owned()
      },
   };
   toast(&format!("Couldn't send {name}: {problem}"));
}
