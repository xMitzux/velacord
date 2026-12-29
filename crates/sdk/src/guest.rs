use crate::{
   Id,
   Plugin,
   Spot,
   Tree,
   Verdict,
   chat::Gesture,
   commands::{
      Answer,
      Call,
      Hint,
   },
   events::Heard,
   marks::Drawing,
   menus::{
      Choice,
      On,
      Subject,
   },
   options::{
      Options,
      Value,
   },
   rest::Request,
   typing::Input,
   view::Touch,
};

fn known<P: Plugin>(tag: u32) -> Option<P::Tag> {
   P::Tag::try_from(tag).ok()
}

#[allow(unexpected_cfgs)]
pub async fn start<P: Plugin>() -> Result<(), String> {
   #[cfg(velacord_dev)]
   std::panic::set_hook(Box::new(|panic| {
      crate::app::alarm(&panic.to_string());
   }));
   P::Options::show();
   P::start().await
}

pub async fn later<P: Plugin>(tag: u32, about: Id) {
   if let Some(tag) = known::<P>(tag) {
      P::later(tag, about).await;
   }
}

pub async fn changed<P: Plugin>(key: String, value: Value) {
   if let Some((key, now)) = P::Options::changed(key, value) {
      P::changed(key, now).await;
   }
}

pub async fn run<P: Plugin>(tag: u32, call: Call) -> Answer {
   match known::<P>(tag) {
      Some(tag) => P::run(tag, call).await,
      None => Answer::Nothing,
   }
}

pub async fn hints<P: Plugin>(tag: u32, call: Call, field: String, typed: String) -> Vec<Hint> {
   match known::<P>(tag) {
      Some(tag) => P::hints(tag, call, field, typed).await,
      None => Vec::new(),
   }
}

pub async fn touched<P: Plugin>(tag: u32, touch: Touch, spot: Spot) {
   if let Some(tag) = known::<P>(tag) {
      P::touched(tag, touch, spot).await;
   }
}

#[must_use]
pub fn draw<P: Plugin>(tag: u32, about: Id) -> Option<Drawing> {
   P::draw(known::<P>(tag)?, about)
}

fn row(subject: &Subject) -> Option<(On, Id)> {
   match subject {
      Subject::Person(id) => Some((On::Person, *id)),
      Subject::Channel(id) => Some((On::Channel, *id)),
      Subject::Guild(id) => Some((On::Guild, *id)),
      _ => None,
   }
}

pub async fn chosen<P: Plugin>(tag: u32, child: Option<u32>, subject: Subject) {
   let Some(tag) = known::<P>(tag) else {
      return;
   };
   if let Some((on, id)) = row(&subject) {
      return P::row_chosen(tag, child, on, id).await;
   }
   match subject {
      Subject::Message(message) => P::message_chosen(tag, child, &message).await,
      Subject::Gif(gif) => P::gif_chosen(tag, gif).await,
      Subject::Emoji(emoji) => P::emoji_chosen(tag, emoji).await,
      Subject::Sticker(sticker) => P::sticker_chosen(tag, sticker).await,
      Subject::Person(_) | Subject::Channel(_) | Subject::Guild(_) => {},
   }
}

#[must_use]
pub fn fits<P: Plugin>(tag: u32, subject: &Subject) -> bool {
   known::<P>(tag).is_some_and(|tag| {
      match (row(subject), subject) {
         (Some((on, id)), _) => P::row_fits(tag, on, id),
         (None, Subject::Message(message)) => P::message_fits(tag, message),
         (None, _) => true,
      }
   })
}

#[must_use]
pub fn children<P: Plugin>(tag: u32, subject: &Subject) -> Vec<Choice> {
   let asked = known::<P>(tag).zip(row(subject));
   asked.map_or_else(Vec::new, |(tag, (on, id))| P::row_children(tag, on, id))
}

#[must_use]
pub fn tapped<P: Plugin>(tag: u32, message: &Tree) -> Option<Gesture> {
   P::tapped(known::<P>(tag)?, message)
}

#[must_use]
pub fn may_join<P: Plugin>(tag: u32, channel: Id) -> bool {
   known::<P>(tag).is_none_or(|tag| P::may_join(tag, channel))
}

pub async fn heard<P: Plugin>(tag: u32, name: String, data: Tree) {
   if let Some(tag) = known::<P>(tag) {
      P::heard(tag, &Heard { name, data }).await;
   }
}

#[must_use]
pub fn passes<P: Plugin>(tag: u32, name: String, data: Tree) -> bool {
   known::<P>(tag).is_none_or(|tag| P::passes(tag, &Heard { name, data }))
}

pub async fn answered<P: Plugin>(tag: u32, request: Request, status: u16, body: Tree) {
   if let Some(tag) = known::<P>(tag) {
      P::answered(tag, request, status, &body).await;
   }
}

#[must_use]
pub fn asked<P: Plugin>(tag: u32, request: Request, body: &Tree) -> Verdict {
   known::<P>(tag).map_or(Verdict::Keep, |tag| P::asked(tag, request, body))
}

pub async fn held<P: Plugin>(
   tag: u32,
   request: Request,
   status: u16,
   body: Tree,
) -> Option<(u16, String)> {
   P::held(known::<P>(tag)?, request, status, &body).await
}

#[must_use]
pub fn before<P: Plugin>(tag: u32, input: Input, spot: Spot) -> Verdict {
   let Some(tag) = known::<P>(tag) else {
      return Verdict::Keep;
   };
   match input {
      Input::Send(text) => P::before_send(tag, text, spot),
      Input::Key(key) => P::before_key(tag, key, spot),
      Input::Paste(text) => P::before_paste(tag, text, spot),
      Input::Emoji(emoji) => P::before_emoji(tag, emoji, spot),
      Input::Sticker(sticker) => P::before_sticker(tag, sticker, spot),
   }
}

#[must_use]
pub fn leaving<P: Plugin>(tag: u32, op: u32, json: String) -> Verdict {
   known::<P>(tag).map_or(Verdict::Keep, |tag| P::leaving(tag, op, json))
}
