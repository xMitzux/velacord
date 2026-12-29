use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data::Kind,
   rest,
   screen,
   web,
};

const NOW_PLAYING: &str = "https://api.spotify.com/v1/me/player/currently-playing";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Track,
   Album,
   Artist,
}

#[derive(Default)]
struct State {
   account:  Option<u64>,
   token:    Option<String>,
   commands: Vec<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

enum Problem {
   NoAccount,
   NothingPlaying,
   Failed,
}

impl Problem {
   const fn text(&self) -> &'static str {
      match self {
         Self::NoAccount => "Connect Spotify in Discord's Connections settings first",
         Self::NothingPlaying => "Nothing is playing on Spotify right now",
         Self::Failed => "Couldn't reach Spotify. Try again in a moment",
      }
   }
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value
      .and_then(|value| value.as_text())
      .filter(|text| !text.is_empty())
}

async fn discord_json(path: &str) -> Option<Tree> {
   let response = rest::get(path.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   response.body.tree()
}

async fn fresh_token(refused: Option<&str>) -> Result<String, Problem> {
   let connections = discord_json("/users/@me/connections")
      .await
      .ok_or(Problem::Failed)?;
   let spotify = connections
      .items()
      .into_iter()
      .find(|connection| text_of(connection.at("type")).as_deref() == Some("spotify"))
      .ok_or(Problem::NoAccount)?;
   if let Some(token) =
      text_of(spotify.at("access_token")).filter(|token| Some(token.as_str()) != refused)
   {
      return Ok(token);
   }
   let id = text_of(spotify.at("id")).ok_or(Problem::NoAccount)?;
   let answer = discord_json(&format!("/users/@me/connections/spotify/{id}/access-token"))
      .await
      .ok_or(Problem::Failed)?;
   text_of(answer.at("access_token")).ok_or(Problem::Failed)
}

async fn playing_with(token: &str) -> Result<Option<Tree>, u16> {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     NOW_PLAYING.to_owned(),
      headers: vec![("Authorization".to_owned(), format!("Bearer {token}"))],
      body:    None,
   })
   .await
   .map_err(|err| {
      app::warn(&format!("spotify-share-commands: {err:?}"));
      0_u16
   })?;
   match response.status {
      204 => Ok(None),
      200..300 => {
         Ok(String::from_utf8(response.body)
            .ok()
            .and_then(|text| Tree::parse(&text)))
      },
      status => Err(status),
   }
}

async fn now_playing() -> Result<Tree, Problem> {
   let account = app::me();
   let cached = STATE.with_borrow_mut(|state| {
      if state.account != account {
         state.account = account;
         state.token = None;
      }
      state.token.clone()
   });
   let token = match cached {
      Some(token) => token,
      None => fresh_token(None).await?,
   };
   let answer = match playing_with(&token).await {
      Err(401) => {
         let token = fresh_token(Some(&token)).await?;
         STATE.with_borrow_mut(|state| state.token = Some(token.clone()));
         playing_with(&token).await
      },
      other => {
         STATE.with_borrow_mut(|state| state.token = Some(token));
         other
      },
   };
   let json = answer
      .map_err(|_| Problem::Failed)?
      .ok_or(Problem::NothingPlaying)?;
   json
      .at("item")
      .filter(|item| item.sort() == Kind::Object)
      .ok_or(Problem::NothingPlaying)
}

fn link_of(value: &Tree) -> Option<String> {
   text_of(value.at("external_urls")?.at("spotify"))
}

fn first_link(value: Option<Tree>) -> Option<String> {
   value.as_ref().and_then(link_of)
}

fn pick_link(hook: Hook, item: &Tree) -> Option<String> {
   match hook {
      Hook::Track => link_of(item),
      Hook::Album => first_link(item.at("album")).or_else(|| first_link(item.at("show"))),
      Hook::Artist => {
         first_link(
            item
               .at("artists")
               .and_then(|artists| artists.items().into_iter().next()),
         )
         .or_else(|| first_link(item.at("show")))
      },
   }
}

const fn what(hook: Hook) -> &'static str {
   match hook {
      Hook::Track => "song",
      Hook::Album => "album",
      Hook::Artist => "artist",
   }
}

struct SpotifyShareCommands;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shares the Spotify song, album or artist you are listening to with /track, /album and /artist",
   warning: "Asks Spotify what you are playing when you use a command, through the Spotify account connected to Discord",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SpotifyShareCommands {
   async fn start() -> Result<(), String> {
      let commands = [
         (
            Hook::Track,
            "track",
            "Sends a link to the song you are playing on Spotify",
         ),
         (
            Hook::Album,
            "album",
            "Sends a link to the album you are playing on Spotify",
         ),
         (
            Hook::Artist,
            "artist",
            "Sends a link to the artist you are playing on Spotify",
         ),
      ]
      .into_iter()
      .filter_map(|(hook, name, description)| {
         commands::add(hook, name, description, None, &Form::Words)
            .inspect_err(|err| app::note(&format!("spotify-share-commands: no /{name}: {err:?}")))
            .ok()
      })
      .collect::<Vec<_>>();
      if commands.is_empty() {
         return Err("none of the commands could be added".to_owned());
      }
      STATE.with_borrow_mut(|state| state.commands = commands);
      Ok(())
   }

   async fn run(tag: Hook, _call: Call) -> commands::Answer {
      let item = match now_playing().await {
         Ok(item) => item,
         Err(problem) => {
            screen::toast(problem.text());
            return commands::Answer::Nothing;
         },
      };
      match pick_link(tag, &item) {
         Some(link) => {
            screen::toast(&format!("Shared the {} you are playing", what(tag)));
            commands::Answer::Send(link)
         },
         None => {
            screen::toast(&format!(
               "Spotify didn't give a link for this {}",
               what(tag)
            ));
            commands::Answer::Nothing
         },
      }
   }
}
