use velacord_sdk::{
   Spot,
   app,
   build,
   commands,
   commands::{
      Call,
      Slash,
   },
   data::Kind,
   past,
   proto,
   proto::Proto,
   rest,
   screen,
   screen::Shown,
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const PLUGIN: &str = "privacy-settings";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const PRIVACY: u64 = 8;
const STATUS: u64 = 11;
const GREEN: u32 = 0xFF57_F287;
const AMBER: u32 = 0xFFF0_B232;

struct Line {
   title: &'static str,
   value: String,
   hint:  String,
   open:  bool,
}

struct Connection {
   kind:     String,
   name:     String,
   shown:    bool,
   activity: bool,
}

velacord_sdk::memory! {
   PAGE: Option<(Shown, Node)>;
   BUSY: bool;
}

async fn connections() -> Option<Vec<Connection>> {
   let response = rest::get("/users/@me/connections".to_owned())
      .await
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: connections: {err:?}")))
      .ok()?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!("{PLUGIN}: connections HTTP {}", response.status));
      return None;
   }
   let list = response
      .body
      .tree()
      .filter(|list| list.sort() == Kind::List)?;
   Some(
      list
         .items()
         .iter()
         .map(|item| {
            let text = |key: &str| {
               item
                  .field(key)
                  .and_then(|value| value.as_text())
                  .unwrap_or_default()
            };
            Connection {
               kind:     text("type"),
               name:     text("name"),
               shown:    item.whole("visibility") == Some(1),
               activity: item.truth("show_activity").unwrap_or(false),
            }
         })
         .collect(),
   )
}

async fn my_servers() -> Vec<u64> {
   past::rows("SELECT k FROM guilds", Vec::new())
      .await
      .iter()
      .filter_map(|row| row.number(0))
      .collect()
}

fn service(kind: &str) -> String {
   match kind {
      "battlenet" => "Battle.net".to_owned(),
      "bluesky" => "Bluesky".to_owned(),
      "crunchyroll" => "Crunchyroll".to_owned(),
      "ebay" => "eBay".to_owned(),
      "epicgames" => "Epic Games".to_owned(),
      "github" => "GitHub".to_owned(),
      "leagueoflegends" => "League of Legends".to_owned(),
      "paypal" => "PayPal".to_owned(),
      "playstation" | "playstation-stg" => "PlayStation".to_owned(),
      "riotgames" => "Riot Games".to_owned(),
      "tiktok" => "TikTok".to_owned(),
      "twitter" => "X".to_owned(),
      "xbox" => "Xbox".to_owned(),
      "youtube" => "YouTube".to_owned(),
      other => {
         let mut letters = other.chars();
         letters
            .next()
            .map(|first| first.to_uppercase().collect::<String>() + letters.as_str())
            .unwrap_or_default()
      },
   }
}

fn requests_from_friends(privacy: &Proto) -> Line {
   let flags = privacy.part_number(11);
   let (value, open) = match flags {
      None => ("Everyone".to_owned(), true),
      Some(flags) if flags & 8 != 0 => ("Everyone".to_owned(), true),
      Some(flags) => {
         let mut who = Vec::new();
         if flags & 2 != 0 {
            who.push("friends of friends");
         }
         if flags & 4 != 0 {
            who.push("people in your servers");
         }
         if who.is_empty() {
            ("Nobody".to_owned(), false)
         } else {
            (format!("Only {}", who.join(" and ")), false)
         }
      },
   };
   Line {
      title: "Who can send you friend requests",
      value,
      hint: "Settings, Content and social, Friend requests".to_owned(),
      open,
   }
}

fn discovery(privacy: &Proto) -> Option<Line> {
   let flags = privacy.part_number(12)?;
   let mut ways = Vec::new();
   if flags & 2 != 0 {
      ways.push("phone number");
   }
   if flags & 4 != 0 {
      ways.push("email address");
   }
   Some(Line {
      title: "Who can find you by your contact details",
      value: if ways.is_empty() {
         "Nobody".to_owned()
      } else {
         format!("People who have your {}", ways.join(" or "))
      },
      hint:  "Settings, Content and social, Discoverability".to_owned(),
      open:  !ways.is_empty(),
   })
}

fn in_servers(list: &[u64], servers: &[u64]) -> usize {
   servers
      .iter()
      .filter(|server| list.contains(server))
      .count()
}

fn server_lines(privacy: &Proto, servers: &[u64]) -> Vec<Line> {
   let total = servers.len();
   let mut lines = Vec::new();
   let blocked_dms = in_servers(&privacy.ids(3), servers);
   lines.push(Line {
      title: "Direct messages from server members",
      value: format!("Allowed in {} of {total} servers", total - blocked_dms),
      hint:  "Change it per server in its privacy settings".to_owned(),
      open:  blocked_dms < total,
   });
   let hidden_activity = in_servers(&privacy.ids(13), servers);
   lines.push(Line {
      title: "Servers that see your activity",
      value: format!("{} of {total}", total - hidden_activity),
      hint:  "Change it per server in its privacy settings".to_owned(),
      open:  hidden_activity < total,
   });
   let no_joining = in_servers(&privacy.ids(15), servers);
   lines.push(Line {
      title: "Servers where people can join your activity",
      value: format!("{} of {total}", total - no_joining),
      hint:  "Only matters for games that support joining".to_owned(),
      open:  no_joining < total,
   });
   lines
}

fn status_lines(settings: &Proto) -> Vec<Line> {
   let Some(status) = settings.part(STATUS) else {
      return Vec::new();
   };
   let mut lines = Vec::new();
   let chosen = status
      .part(1)
      .and_then(|chosen| chosen.text(1))
      .filter(|text| !text.is_empty())
      .unwrap_or_else(|| "online".to_owned());
   let label = match chosen.as_str() {
      "idle" => "Idle",
      "dnd" => "Do not disturb",
      "invisible" => "Invisible",
      _ => "Online",
   };
   lines.push(Line {
      title: "Your status",
      value: label.to_owned(),
      hint:  if chosen == "invisible" {
         "Others see you as offline".to_owned()
      } else {
         "Others see this status next to your name".to_owned()
      },
      open:  chosen != "invisible",
   });
   let shows_game = status.part_number(3) != Some(0);
   lines.push(Line {
      title: "Share your activity",
      value: if shows_game {
         "On".to_owned()
      } else {
         "Off".to_owned()
      },
      hint:  "Games, music and apps you use show on your profile".to_owned(),
      open:  shows_game,
   });
   lines
}

fn line_node(line: &Line) -> Option<Node> {
   let row = build::row(0, Gap::Small)?;
   let words = build::column(0, Gap::Tiny)?;
   build::add(&words, build::text(line.title, Lettering::Label));
   build::add(&words, build::text(&line.hint, Lettering::Quiet));
   row.put(&words, None);
   build::add(
      &row,
      build::badge(&line.value, if line.open { AMBER } else { GREEN }),
   );
   Some(row)
}

fn build(account: &[Line], servers: &[Line], links: Option<&[Connection]>) -> Option<Node> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   build::add(
      &column,
      build::text(
         "Yellow means other people can see or reach you that way. Green means it is closed. Nothing here is changed for you.",
         Lettering::Quiet,
      ),
   );
   let card = build::card(Some("Account"), None)?;
   for line in account {
      build::add(&card, line_node(line));
   }
   column.put(&card, None);
   if !servers.is_empty() {
      let card = build::card(Some("Servers"), None)?;
      for line in servers {
         build::add(&card, line_node(line));
      }
      column.put(&card, None);
   }
   let card = build::card(Some("Linked accounts"), None)?;
   match links {
      None => {
         build::add(
            &card,
            build::text(
               "Discord didn't share your linked accounts right now",
               Lettering::Quiet,
            ),
         )
      },
      Some([]) => {
         build::add(
            &card,
            build::text("No accounts are linked", Lettering::Quiet),
         )
      },
      Some(links) => {
         for link in links {
            let row = build::row(0, Gap::Small)?;
            let label = if link.name.is_empty() {
               service(&link.kind)
            } else {
               format!("{}: {}", service(&link.kind), link.name)
            };
            build::add(&row, build::text(&label, Lettering::Normal));
            build::add(
               &row,
               build::badge(
                  if link.shown {
                     "On your profile"
                  } else {
                     "Hidden"
                  },
                  if link.shown { AMBER } else { GREEN },
               ),
            );
            if link.activity {
               build::add(&row, build::badge("Shares activity", AMBER));
            }
            card.put(&row, None);
         }
      },
   }
   column.put(&card, None);
   build::add(
      &column,
      build::text(
         "Discord's own defaults count where you never changed a setting.",
         Lettering::Quiet,
      ),
   );
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

async fn show() {
   if BUSY.replace(true) {
      screen::toast("Still checking, one moment");
      return;
   }
   let settings = proto::my_settings().await;
   let links = connections().await;
   let servers = my_servers().await;
   BUSY.set(false);
   let Some(settings) = settings else {
      screen::toast("Discord didn't share your privacy settings right now. Try again in a moment");
      return;
   };
   let settings = Proto::read(&settings).unwrap_or_default();
   let privacy = settings.part(PRIVACY).unwrap_or_default();
   let mut account = vec![requests_from_friends(&privacy)];
   account.extend(discovery(&privacy));
   account.extend(status_lines(&settings));
   let server_lines = if servers.is_empty() {
      Vec::new()
   } else {
      server_lines(&privacy, &servers)
   };
   PAGE.set(None);
   let Some(root) = build(&account, &server_lines, links.as_deref()) else {
      screen::toast("The privacy overview could not be opened");
      return;
   };
   match screen::open_page("Privacy overview", &root) {
      Ok(mounted) => PAGE.set(Some((mounted, root))),
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("The privacy overview could not be opened");
      },
   }
}

struct PrivacySettings;

#[velacord_sdk::plugin(
   description: "Adds a /privacysettings command that shows in one place who can add you, message you, find you and see your activity and linked accounts",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for PrivacySettings {
   async fn start() -> Result<(), String> {
      Slash::new(
         "privacysettings",
         "See who can reach you and what others see",
      )
      .needed(COMMAND)?;
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      show().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
