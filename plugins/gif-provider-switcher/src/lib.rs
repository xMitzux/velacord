mod gif;
mod giphy;
mod tenor;
mod web;

use std::cell::RefCell;

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   ui_handler::Event,
};
use gif::{
   Ask,
   Category,
   Gif,
};
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
      respond_locally,
   },
   entities::Body,
   log::{
      Level,
      write,
   },
   settings::{
      Value,
      set,
   },
   storage,
   types::Place,
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Toggle,
      UiError,
      mount,
      toast,
   },
};
use velacord_sdk::Slot;

const SETTING: &str = "provider";
const OLD_CHOICE: &str = "picked";
const GIF_REQUESTS: &str = "/gifs/";
const PICKED_REPORT: &str = "/gifs/select";
const MOST_RESULTS: usize = 100;
const USUAL_TRENDING: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Provider {
   #[choice(value = "tenor", label = "Tenor")]
   Tenor,
   #[choice(value = "giphy", label = "Giphy")]
   Giphy,
   #[choice(value = "klipy", label = "Klipy (Discord's own)")]
   Klipy,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "provider",
      title = "GIF provider",
      description = "The site the GIF picker shows results from. The menu in the GIF picker switches it too",
      default = Provider::Tenor
   )]
   provider: Provider,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Answers,
   Reports,
   Menu,
   PickTenor,
   PickGiphy,
   PickKlipy,
}

impl Hook {
   const fn picks(self) -> Option<Provider> {
      match self {
         Self::PickTenor => Some(Provider::Tenor),
         Self::PickGiphy => Some(Provider::Giphy),
         Self::PickKlipy => Some(Provider::Klipy),
         Self::Answers | Self::Reports | Self::Menu => None,
      }
   }
}

const MENU_ROWS: [(Hook, Provider, &str); 3] = [
   (Hook::PickTenor, Provider::Tenor, "Tenor"),
   (Hook::PickGiphy, Provider::Giphy, "Giphy"),
   (Hook::PickKlipy, Provider::Klipy, "Klipy"),
];

struct Menu {
   _mounted: Mounted,
   _button:  Node,
   rows:     Vec<Node>,
}

#[derive(Default)]
struct State {
   interceptors: Vec<Interceptor>,
   menu:         Option<Menu>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn row(name: &str, ticked: bool) -> Component {
   Component::Toggle(Toggle {
      label: name.to_owned(),
      on:    ticked,
   })
}

fn build_menu(chosen: Provider) -> Result<Menu, UiError> {
   let button = Node::create(Hook::Menu.into(), &Component::Button(Button {
      label:    "GIF provider".to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   }))?;
   let mut rows = Vec::with_capacity(MENU_ROWS.len());
   for (hook, provider, name) in MENU_ROWS {
      let entry = Node::create(hook.into(), &row(name, provider == chosen))?;
      button.insert(&entry, None);
      rows.push(entry);
   }
   let mounted = mount(Slot::GifPicker.name(), &button)?;
   Ok(Menu {
      _mounted: mounted,
      _button: button,
      rows,
   })
}

fn tick(chosen: Provider) {
   STATE.with_borrow(|state| {
      let Some(menu) = &state.menu else {
         return;
      };
      for (entry, (_, provider, name)) in menu.rows.iter().zip(MENU_ROWS) {
         if let Err(err) = entry.update(&row(name, provider == chosen)) {
            write(Level::Warn, &format!("gif-provider-switcher: the menu shows an old choice: {}", err.name()));
         }
      }
   });
}

fn move_old_choice() -> Result<(), String> {
   let Some(saved) = storage::get(OLD_CHOICE) else {
      return Ok(());
   };
   if let Some(provider) = String::parse(&saved).and_then(|name| name.parse::<Provider>().ok())
      && !set(SETTING, &Value::Text(provider.as_str().to_owned()))
   {
      return Err("The GIF provider you picked could not be loaded".to_owned());
   }
   storage::delete(OLD_CHOICE);
   Ok(())
}

fn parameter(request: &Request, name: &str) -> Option<String> {
   request
      .query
      .iter()
      .find(|(key, value)| key == name && !value.is_empty())
      .map(|(_, value)| value.clone())
}

fn ask_in(request: &Request, usual_limit: usize) -> Ask {
   let limit = parameter(request, "limit")
      .and_then(|limit| limit.parse::<usize>().ok())
      .unwrap_or(usual_limit);
   Ask {
      words:  parameter(request, "q").unwrap_or_default(),
      limit:  limit.clamp(1, MOST_RESULTS),
      format: parameter(request, "media_format").unwrap_or_else(|| "mp4".to_owned()),
      locale: parameter(request, "locale").unwrap_or_else(|| "en-US".to_owned()),
   }
}

#[derive(velacord_sdk::ToJson)]
struct FrontPage {
   categories: Vec<Category>,
   gifs:       Vec<Gif>,
}

#[derive(Clone, Copy)]
enum Service {
   Tenor,
   Giphy,
}

impl Service {
   const fn of(provider: Provider) -> Option<Self> {
      match provider {
         Provider::Tenor => Some(Self::Tenor),
         Provider::Giphy => Some(Self::Giphy),
         Provider::Klipy => None,
      }
   }

   const fn name(self) -> &'static str {
      match self {
         Self::Tenor => "Tenor",
         Self::Giphy => "Giphy",
      }
   }

   async fn search(self, ask: &Ask) -> Result<String, String> {
      let gifs = match self {
         Self::Tenor => tenor::search(ask).await?,
         Self::Giphy => giphy::search(ask).await?,
      };
      Ok(gifs.to_json())
   }

   async fn suggest(self, ask: &Ask) -> Result<String, String> {
      let words = match self {
         Self::Tenor => tenor::suggest(ask).await?,
         Self::Giphy => giphy::suggest(ask).await?,
      };
      Ok(words.to_json())
   }

   async fn trending(self, ask: &Ask) -> Result<Vec<Gif>, String> {
      match self {
         Self::Tenor => tenor::trending(ask).await,
         Self::Giphy => giphy::trending(ask).await,
      }
   }

   async fn front_page(self, ask: &Ask) -> Result<String, String> {
      let categories = match self {
         Self::Tenor => tenor::categories(ask).await?,
         Self::Giphy => giphy::categories(ask).await?,
      };
      let gifs = self.trending(ask).await?;
      Ok(FrontPage { categories, gifs }.to_json())
   }

   async fn answer(self, request: &Request) -> Option<Result<String, String>> {
      let page = request.path.split('?').next()?;
      let ask = match page {
         "/gifs/trending-gifs" => ask_in(request, USUAL_TRENDING),
         _ => ask_in(request, MOST_RESULTS),
      };
      match page {
         "/gifs/search" if !ask.words.is_empty() => Some(self.search(&ask).await),
         "/gifs/suggest" if !ask.words.is_empty() => Some(self.suggest(&ask).await),
         "/gifs/trending-gifs" => Some(self.trending(&ask).await.map(|gifs| gifs.to_json())),
         "/gifs/trending" => Some(self.front_page(&Ask { limit: 1, ..ask }).await),
         _ => None,
      }
   }
}

struct GifProviderSwitcher;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, http],
   description: "Searches Tenor or Giphy from Discord's GIF picker, with a menu to switch between them and Discord's own search",
   warning: "With Tenor or Giphy picked, sends your GIF searches and your language there and asks them for popular GIFs when you open the GIF picker. Tenor is the default. The keys for both are built into the plugin and the same for everyone. Klipy is Discord's own search",
   version: "0.4.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
)]
impl Plugin for GifProviderSwitcher {
   async fn init() -> Result<(), String> {
      move_old_choice()?;
      let answers = intercept_responses(Hook::Answers.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: GIF_REQUESTS.to_owned(),
            suffix: None,
         }),
      });
      let reports = intercept_requests(Hook::Reports.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Endpoint::Path(Pattern {
            prefix: PICKED_REPORT.to_owned(),
            suffix: None,
         }),
      });
      let menu = build_menu(Options::load().provider);
      if let Err(err) = &menu {
         write(Level::Info, &format!("gif-provider-switcher: no menu in the GIF picker here: {}", err.name()));
      }
      STATE.with_borrow_mut(|state| {
         state.interceptors = vec![answers, reports];
         state.menu = menu.ok();
      });
      Ok(())
   }

   async fn discord_rewrite_response(_tag: Hook, request: Request, _status: u16, _body: &Body) -> Option<Response> {
      let service = Service::of(Options::load().provider)?;
      match service.answer(&request).await? {
         Ok(body) => Some(Response { status: 200, body }),
         Err(reason) => {
            write(
               Level::Warn,
               &format!("gif-provider-switcher: {} failed, Discord's own results stay: {reason}", service.name()),
            );
            None
         },
      }
   }

   fn discord_request(_tag: Hook, _request: Request, _body: &Body) -> RequestVerdict {
      if Service::of(Options::load().provider).is_none() {
         return RequestVerdict::Keep;
      }
      respond_locally(204, "");
      RequestVerdict::Drop
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      let (Some(provider), Event::Toggled(_)) = (tag.picks(), event) else {
         return;
      };
      if !set(SETTING, &Value::Text(provider.as_str().to_owned())) {
         write(Level::Warn, "gif-provider-switcher: the picked provider could not be saved");
         toast("Couldn't switch the GIF provider");
      }
      tick(Options::load().provider);
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      tick(options.provider);
   }
}
