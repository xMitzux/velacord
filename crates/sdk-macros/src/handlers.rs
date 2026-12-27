use proc_macro2::TokenStream;
use quote::{
   format_ident,
   quote,
};
use syn::{
   Expr,
   Ident,
   Path,
   Token,
   Type,
   braced,
   parenthesized,
   parse::{
      Parse,
      ParseStream,
   },
};

mod word {
   syn::custom_keyword!(needs);
}

pub fn table() -> TokenStream {
   let own = quote!(exports::velacord::plugin);
   let commands = quote!(velacord::plugin::commands);
   let composer = quote!(velacord::plugin::composer);
   let discord = quote!(velacord::plugin::discord);
   let entities = quote!(velacord::plugin::entities);
   let ui = quote!(velacord::plugin::ui);
   let payload = quote!(&velacord::plugin::gateway::Payload);
   let place = quote!(velacord::plugin::types::Place);
   quote! {
      settings_handler {
         async fn setting_changed as on_change(key: String, value: velacord::plugin::settings::Value);
         async fn setting_pressed as on_press(key: String);
      }
      ui_handler {
         async fn ui_event as on_event(tag, event: #own::ui_handler::Event, place: #place);
         fn render(tag, id: u64) -> Option<#ui::Rendered> = None;
         fn action_visible(tag, message: &#entities::Message) -> bool = true else false;
         async fn message_action as on_message_action(tag, child: Option<u32>, message: &#entities::Message);
         fn double_tapped(tag, message: &#entities::Message) -> Option<#ui::Gesture> = None;
      }
      menu_handler {
         fn menu_action_visible(tag, target: #ui::MenuTarget, id: u64) -> bool = true else false;
         fn menu_children(tag, target: #ui::MenuTarget, id: u64) -> Vec<#ui::Choice> = Vec::new();
         async fn menu_action as on_menu_action(tag, child: Option<u32>, target: #ui::MenuTarget, id: u64);
      }
      gif_handler {
         async fn gif_action as on_gif_action(tag, gif: #ui::PickedGif);
      }
      emoji_handler {
         async fn emoji_action as on_emoji_action(tag, emoji: #ui::PickedEmoji);
      }
      sticker_handler {
         async fn sticker_action as on_sticker_action(tag, sticker: #entities::StickerItem);
      }
      voice_join_handler {
         fn voice_join_requested as on_voice_join_request(tag, channel: u64)
            -> #own::voice_join_handler::Verdict = #own::voice_join_handler::Verdict::Keep;
      }
      account_handler {
         async fn account_switched as switched(user: u64);
      }
      dm_list_handler {
         async fn heading_toggled as on_heading_toggled(id: u64, collapsed: bool);
         async fn heading_action as on_heading_action(id: u64, action: velacord::plugin::lists::HeadingAction);
      }
      stopping_handler {
         async fn stopping();
      }
      commands_handler {
         async fn command as run(tag, args: String, place: #place)
            -> #own::commands_handler::Outcome = #own::commands_handler::Outcome::None;
      }
      arguments_handler {
         async fn command_with as run(tag, arguments: Vec<#commands::Argument>, place: #place)
            -> #commands::Outcome = #commands::Outcome::None;
      }
      suggestions_handler {
         async fn suggestions as suggest(
            tag,
            parameter: String,
            typed: String,
            arguments: Vec<#commands::Argument>,
            place: #place,
         ) -> Vec<#commands::Suggestion> = Vec::new();
      }
      invocations_handler {
         async fn invoked as run(tag, invocation: #commands::Invocation, place: #place)
            -> #commands::Outcome = #commands::Outcome::None;
      }
      option_suggestions_handler {
         async fn option_suggestions as suggest(
            tag,
            invocation: #commands::Invocation,
            option: String,
            typed: String,
            place: #place,
         ) -> Vec<#commands::Suggestion> = Vec::new();
      }
      gateway_handler needs gateway {
         async fn gateway_event as on_event(tag, payload: #payload);
      }
      rewrite_handler needs rewrite {
         fn rewrite as on_event(tag, payload: #payload)
            -> #own::rewrite_handler::Verdict = #own::rewrite_handler::Verdict::Keep;
      }
      gateway_send_handler needs gateway_send {
         fn gateway_send as on_send(tag, op: u32, data: String)
            -> #own::gateway_send_handler::Verdict = #own::gateway_send_handler::Verdict::Keep;
      }
      discord_handler needs discord_read {
         async fn discord_response as on_response(
            tag,
            request: #discord::Request,
            status: u16,
            body: &#entities::Body,
         );
      }
      discord_write_handler needs discord_write {
         fn discord_request as on_request(tag, request: #discord::Request, body: &#entities::Body)
            -> #own::discord_write_handler::RequestVerdict
            = #own::discord_write_handler::RequestVerdict::Keep;
         async fn discord_rewrite_response as on_response(
            tag,
            request: #discord::Request,
            status: u16,
            body: &#entities::Body,
         ) -> Option<#discord::Response> = None;
      }
      messages_handler needs messages {
         fn send as on_send(tag, text: String, place: #place)
            -> #own::messages_handler::Verdict = #own::messages_handler::Verdict::Keep;
         fn emoji_picked as on_emoji_pick(tag, emoji: u64, place: #place) -> Option<String> = None;
         fn sticker_picked as on_sticker_pick(tag, sticker: u64, place: #place) -> bool = false;
      }
      composer_handler needs messages {
         fn composer_key as on_key(tag, key: #composer::Keystroke, place: #place)
            -> #own::composer_handler::KeyVerdict = #own::composer_handler::KeyVerdict::Keep;
         fn composer_paste as on_paste(tag, text: String, place: #place)
            -> #own::composer_handler::PasteVerdict = #own::composer_handler::PasteVerdict::Keep;
      }
   }
}

pub struct Table(pub Vec<Handler>);

pub struct Handler {
   pub module: Ident,
   pub grant:  Option<Ident>,
   pub calls:  Vec<Call>,
}

pub struct Call {
   asynchronous: Option<Token![async]>,
   pub method:   Ident,
   export:       Ident,
   tagged:       bool,
   args:         Vec<(Ident, Type)>,
   answer:       Option<Answer>,
}

struct Answer {
   ty:      Type,
   usual:   Expr,
   unknown: Expr,
}

impl Parse for Table {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let mut handlers = Vec::new();
      while !input.is_empty() {
         handlers.push(input.parse()?);
      }
      Ok(Self(handlers))
   }
}

impl Parse for Handler {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let module = input.parse()?;
      let grant = match input.parse::<Option<word::needs>>()? {
         Some(_) => Some(input.parse()?),
         None => None,
      };
      let body;
      braced!(body in input);
      let mut calls = Vec::new();
      while !body.is_empty() {
         calls.push(body.parse()?);
      }
      Ok(Self {
         module,
         grant,
         calls,
      })
   }
}

impl Parse for Call {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let asynchronous = input.parse()?;
      input.parse::<Token![fn]>()?;
      let method: Ident = input.parse()?;
      let export = match input.parse::<Option<Token![as]>>()? {
         Some(_) => input.parse()?,
         None => method.clone(),
      };
      let inside;
      parenthesized!(inside in input);
      let (mut tagged, mut args) = (false, Vec::new());
      while !inside.is_empty() {
         let name = inside.parse()?;
         match inside.parse::<Option<Token![:]>>()? {
            Some(_) => args.push((name, inside.parse()?)),
            None => tagged = true,
         }
         inside.parse::<Option<Token![,]>>()?;
      }
      let answer = match input.parse::<Option<Token![->]>>()? {
         Some(_) => Some(input.parse()?),
         None => None,
      };
      input.parse::<Token![;]>()?;
      Ok(Self {
         asynchronous,
         method,
         export,
         tagged,
         args,
         answer,
      })
   }
}

impl Parse for Answer {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let ty = input.parse()?;
      input.parse::<Token![=]>()?;
      let usual: Expr = input.parse()?;
      let unknown = match input.parse::<Option<Token![else]>>()? {
         Some(_) => input.parse()?,
         None => usual.clone(),
      };
      Ok(Self { ty, usual, unknown })
   }
}

impl Handler {
   pub fn export(&self) -> String {
      self.module.to_string().replace('_', "-")
   }
}

impl Call {
   pub fn default(&self) -> TokenStream {
      let Self {
         asynchronous,
         method,
         ..
      } = self;
      let tag = self.tagged.then(|| quote!(_tag: Tag,));
      let args = self.args.iter().map(|(name, ty)| {
         let name = format_ident!("_{name}");
         quote!(#name: #ty)
      });
      let (returns, usual) = match &self.answer {
         Some(Answer { ty, usual, .. }) => (quote!(-> #ty), quote!(#usual)),
         None => (quote!(), quote!()),
      };
      quote!(#asynchronous fn #method(#tag #(#args),*) #returns { #usual })
   }

   pub fn forward(&self, plugin: &Path) -> TokenStream {
      let Self {
         asynchronous,
         method,
         export,
         ..
      } = self;
      let (returns, unknown) = match &self.answer {
         Some(Answer { ty, unknown, .. }) => (quote!(-> #ty), quote!(#unknown)),
         None => (quote!(), quote!()),
      };
      let (tag, known, passed) = if self.tagged {
         let known = quote! {
            let Ok(tag) = Tag::try_from(tag) else {
               return #unknown;
            };
         };
         (quote!(tag: u32,), known, quote!(tag,))
      } else {
         (quote!(), quote!(), quote!())
      };
      let (names, types): (Vec<_>, Vec<_>) = self.args.iter().map(|(name, ty)| (name, ty)).unzip();
      let wait = asynchronous.map(|_| quote!(.await));
      quote! {
         #asynchronous fn #export(#tag #(#names: #types),*) #returns {
            #known
            <#plugin as Plugin>::#method(#passed #(#names),*) #wait
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use std::{
      fs,
      path::Path,
   };

   use super::*;

   #[test]
   fn every_handler_of_the_interface_is_in_the_table() {
      let Table(handlers) = syn::parse2(table()).expect("the table parses");
      let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../wit");
      let mut found = Vec::new();
      for file in fs::read_dir(folder).expect("the wit folder") {
         let text = fs::read_to_string(file.expect("a file").path()).expect("a wit file");
         for part in text.split("\ninterface ").skip(1) {
            let (name, rest) = part.split_once(" {").expect("an interface has a body");
            if !name.ends_with("-handler") {
               continue;
            }
            let body = rest.split("\n}").next().unwrap_or_default();
            let calls = body
               .lines()
               .filter_map(|line| line.trim().split_once(": "))
               .filter_map(|(call, ty)| {
                  let asynchronous = ty.starts_with("async func(");
                  (asynchronous || ty.starts_with("func("))
                     .then(|| (call.replace('-', "_"), asynchronous))
               });
            let mut calls: Vec<(String, bool)> = calls.collect();
            calls.sort();
            found.push((name.to_owned(), calls));
         }
      }
      found.sort();
      let mut listed: Vec<_> = handlers
         .iter()
         .map(|handler| {
            let calls = handler.calls.iter();
            let mut calls: Vec<_> = calls
               .map(|call| (call.export.to_string(), call.asynchronous.is_some()))
               .collect();
            calls.sort();
            (handler.export(), calls)
         })
         .collect();
      listed.sort();
      assert_eq!(listed, found);
   }
}
