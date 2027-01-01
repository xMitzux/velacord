use crate::{
   Id,
   Message,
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
   glass::DiscordTheme,
   lists::GroupWish,
   marks::Drawing,
   menus::{
      Choice,
      Emoji,
      Gif,
      On,
      Sticker,
   },
   options::Options,
   rest::Request,
   typing::Stroke,
   view::Touch,
};

#[expect(
   async_fn_in_trait,
   reason = "a plugin has one thread, so nothing has to be Send"
)]
pub trait Plugin {
   type Tag: TryFrom<u32>;
   type Options: Options;

   async fn start() -> Result<(), String> {
      Ok(())
   }

   async fn later(_tag: Self::Tag, _about: Id) {}

   async fn stop() {}

   async fn account(_me: Id) {}

   async fn theme(_theme: DiscordTheme) {}

   async fn changed(_key: <Self::Options as Options>::Key, _now: <Self::Options as Options>::Now) {}

   async fn pressed(_key: String) {}

   async fn run(_tag: Self::Tag, _call: Call) -> Answer {
      Answer::Nothing
   }

   async fn hints(_tag: Self::Tag, _call: Call, _field: String, _typed: String) -> Vec<Hint> {
      Vec::new()
   }

   async fn touched(_tag: Self::Tag, _touch: Touch, _spot: Spot) {}

   fn draw(_tag: Self::Tag, _about: Id) -> Option<Drawing> {
      None
   }

   fn message_fits(_tag: Self::Tag, _message: &Message) -> bool {
      true
   }

   fn row_fits(_tag: Self::Tag, _on: On, _id: Id) -> bool {
      true
   }

   fn row_children(_tag: Self::Tag, _on: On, _id: Id) -> Vec<Choice> {
      Vec::new()
   }

   async fn message_chosen(_tag: Self::Tag, _child: Option<u32>, _message: &Message) {}

   async fn row_chosen(_tag: Self::Tag, _child: Option<u32>, _on: On, _id: Id) {}

   async fn gif_chosen(_tag: Self::Tag, _gif: Gif) {}

   async fn emoji_chosen(_tag: Self::Tag, _emoji: Emoji) {}

   async fn sticker_chosen(_tag: Self::Tag, _sticker: Sticker) {}

   fn tapped(_tag: Self::Tag, _message: &Message) -> Option<Gesture> {
      None
   }

   fn may_join(_tag: Self::Tag, _channel: Id) -> bool {
      true
   }

   async fn heard(_tag: Self::Tag, _event: &Heard) {}

   fn passes(_tag: Self::Tag, _event: &Heard) -> bool {
      true
   }

   async fn answered(_tag: Self::Tag, _request: Request, _status: u16, _body: &Tree) {}

   fn asked(_tag: Self::Tag, _request: Request, _body: &Tree) -> Verdict {
      Verdict::Keep
   }

   async fn held(
      _tag: Self::Tag,
      _request: Request,
      _status: u16,
      _body: &Tree,
   ) -> Option<(u16, String)> {
      None
   }

   fn before_send(_tag: Self::Tag, _text: String, _spot: Spot) -> Verdict {
      Verdict::Keep
   }

   fn before_key(_tag: Self::Tag, _key: Stroke, _spot: Spot) -> Verdict {
      Verdict::Keep
   }

   fn before_paste(_tag: Self::Tag, _text: String, _spot: Spot) -> Verdict {
      Verdict::Keep
   }

   fn before_emoji(_tag: Self::Tag, _emoji: Id, _spot: Spot) -> Verdict {
      Verdict::Keep
   }

   fn before_sticker(_tag: Self::Tag, _sticker: Id, _spot: Spot) -> Verdict {
      Verdict::Keep
   }

   fn leaving(_tag: Self::Tag, _op: u32, _json: String) -> Verdict {
      Verdict::Keep
   }

   async fn folded(_group: u64, _closed: bool) {}

   async fn wished(_group: u64, _wish: GroupWish) {}
}
