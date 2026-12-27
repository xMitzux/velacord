use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   entities::Message,
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Image,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      Stack,
      Stat,
      Text,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      open_page,
      toast,
   },
};

const VIOLET: u32 = 0x7C5CF6;
const GREEN: u32 = 0x57F287;
const BLUE: u32 = 0x5B8DEF;
const GOLD: u32 = 0xF6C453;
const DETAIL_LABELS: [&str; 6] = ["Server ID", "Owner", "Created", "You joined", "Invite link", "Language"];
const SAFETY_LABELS: [&str; 2] = ["Verification", "Media filter"];
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const MONTHS: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];
const VERIFICATION: [&str; 5] = [
   "None",
   "Low: verified email",
   "Medium: on Discord for 5 minutes",
   "High: member for 10 minutes",
   "Highest: verified phone",
];
const CONTENT_FILTER: [&str; 3] = [
   "Off",
   "Scan media from members without roles",
   "Scan media from everyone",
];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Open,
   Part,
   CopyId,
   CopyAll,
}

struct Page {
   _mounted: Mounted,
   _nodes:   Vec<Node>,
   id:       u64,
   summary:  String,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil_from_days(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn civil_date(millis: u64) -> String {
   let (year, month, day) = civil_from_days(i64::try_from(millis / 86_400_000).unwrap_or(0));
   let name = MONTHS.get(month).copied().unwrap_or("");
   format!("{day} {name} {year}")
}

fn created_on(id: u64) -> String {
   civil_date((id >> 22) + DISCORD_EPOCH_MS)
}

fn iso_date(text: &str) -> Option<String> {
   let year = text.get(0..4)?;
   let month: usize = text.get(5..7)?.parse().ok()?;
   let day: u32 = text.get(8..10)?.parse().ok()?;
   Some(format!("{day} {} {year}", MONTHS.get(month.checked_sub(1)?)?))
}

fn first_text(rows: &velacord::plugin::stores::Rows) -> Option<String> {
   match rows.rows.first()?.first()? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn stored(query: &str, key: String) -> Option<String> {
   let rows = sql(query.to_owned(), vec![key]).await.ok()?;
   first_text(&rows).filter(|text| !text.is_empty())
}

async fn person(id: u64) -> String {
   let key = format!("{id:020}");
   let shown = stored(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name') FROM users WHERE k = ? LIMIT 1",
      key.clone(),
   )
   .await;
   let username = stored(
      "SELECT json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      key,
   )
   .await;
   match (shown, username) {
      (Some(shown), Some(username)) if shown != username => format!("{shown} (@{username})"),
      (_, Some(username)) => format!("@{username}"),
      (Some(shown), None) => shown,
      (None, None) => format!("User {id}"),
   }
}

async fn fetch(path: String) -> Result<Value, String> {
   let response = get(path).await.map_err(|err| {
      match err {
         RequestError::NoSessionYet => "Discord is still starting. Try again in a moment.",
         RequestError::Network => "Discord could not be reached.",
         RequestError::BadPath => "That server could not be found.",
      }
      .to_owned()
   })?;
   match response.status {
      200 => Value::parse(&response.body).ok_or_else(|| "Discord sent something unexpected.".to_owned()),
      403 | 404 => Err("You can't see this server's details.".to_owned()),
      429 => Err("Discord asked to slow down. Try again in a few seconds.".to_owned()),
      _ => Err("Discord couldn't load this server's details right now. Try again later.".to_owned()),
   }
}

fn count(value: Option<Value>) -> usize {
   value.map(|list| list.items().len()).unwrap_or(0)
}

fn number(guild: &Value, key: &str) -> Option<u64> {
   guild.get(key).and_then(|value| value.unsigned())
}

fn word(guild: &Value, key: &str) -> Option<String> {
   guild
      .get(key)
      .and_then(|value| value.text())
      .filter(|text| !text.trim().is_empty())
}

fn pick(list: &[&str], index: Option<u64>) -> Option<String> {
   let index = usize::try_from(index?).ok()?;
   list.get(index).map(|text| (*text).to_owned())
}

fn readable_feature(feature: &str) -> String {
   let lower = feature.to_lowercase().replace('_', " ");
   let mut chars = lower.chars();
   chars.next().map_or_else(String::new, |first| {
      first.to_uppercase().collect::<String>() + chars.as_str()
   })
}

struct Glance {
   label:  &'static str,
   value:  String,
   hint:   Option<String>,
   accent: Option<u32>,
}

struct Info {
   name:        String,
   icon:        Option<String>,
   description: Option<String>,
   facts:       Vec<(String, String)>,
   glance:      Vec<Glance>,
   features:    Vec<String>,
}

async fn gather(id: u64) -> Result<Info, String> {
   let guild = fetch(format!("/guilds/{id}?with_counts=true")).await?;
   let name = word(&guild, "name").unwrap_or_else(|| "Server".to_owned());
   let icon = word(&guild, "icon").map(|hash| {
      let kind = if hash.starts_with("a_") { "gif" } else { "png" };
      format!("https://cdn.discordapp.com/icons/{id}/{hash}.{kind}?size=128")
   });
   let mut facts = Vec::new();
   let mut glance = Vec::new();
   let mut add = |label: &str, value: String| facts.push((label.to_owned(), value));
   add("Server ID", id.to_string());
   let description = word(&guild, "description");
   if let Some(description) = &description {
      add("Description", description.clone());
   }
   if let Some(owner) = number(&guild, "owner_id") {
      add("Owner", person(owner).await);
   }
   add("Created", created_on(id));
   if let Some(me) = current_user()
      && let Some(joined) = stored(
         "SELECT json_extract(CAST(v AS TEXT), '$.joined_at') FROM members WHERE k = ? LIMIT 1",
         format!("{id:020}:{me:020}"),
      )
      .await
      .and_then(|text| iso_date(&text))
   {
      add("You joined", joined);
   }
   if let Some(members) = number(&guild, "approximate_member_count") {
      let present = number(&guild, "approximate_presence_count");
      let online = present.map(|online| format!(", {online} online")).unwrap_or_default();
      add("Members", format!("{members}{online}"));
      glance.push(Glance {
         label:  "Members",
         value:  members.to_string(),
         hint:   present.map(|online| format!("{online} online")),
         accent: Some(GREEN),
      });
   }
   match fetch(format!("/guilds/{id}/channels")).await {
      Ok(channels) => {
         let list = channels.items();
         let of_kind = |kinds: &[u64]| {
            list
               .iter()
               .filter(|channel| {
                  channel
                     .get("type")
                     .and_then(|kind| kind.unsigned())
                     .is_some_and(|kind| kinds.contains(&kind))
               })
               .count()
         };
         let (text_count, voice_count, category_count) =
            (of_kind(&[0, 5, 15, 16]), of_kind(&[2, 13]), of_kind(&[4]));
         add(
            "Channels",
            format!("{text_count} text, {voice_count} voice, {category_count} categories"),
         );
         glance.push(Glance {
            label:  "Channels",
            value:  (text_count + voice_count).to_string(),
            hint:   Some(format!(
               "{text_count} text \u{b7} {voice_count} voice \u{b7} {category_count} categories"
            )),
            accent: Some(BLUE),
         });
      },
      Err(err) => write(Level::Info, &format!("server-info: channels: {err}")),
   }
   let roles = count(guild.get("roles"));
   add("Roles", roles.to_string());
   glance.push(Glance {
      label:  "Roles",
      value:  roles.to_string(),
      hint:   None,
      accent: Some(VIOLET),
   });
   let (emojis, stickers) = (count(guild.get("emojis")), count(guild.get("stickers")));
   add("Emojis and stickers", format!("{emojis} emojis, {stickers} stickers"));
   glance.push(Glance {
      label:  "Emojis",
      value:  emojis.to_string(),
      hint:   Some(if stickers == 0 {
         "no stickers".to_owned()
      } else {
         format!("{stickers} stickers")
      }),
      accent: None,
   });
   let boosts = number(&guild, "premium_subscription_count").unwrap_or(0);
   let tier = number(&guild, "premium_tier").unwrap_or(0);
   add("Boosts", format!("{boosts} boosts, level {tier}"));
   glance.push(Glance {
      label:  "Boosts",
      value:  if boosts == 0 { "\u{2014}".to_owned() } else { boosts.to_string() },
      hint:   Some(if tier == 0 { "no boost level yet".to_owned() } else { format!("level {tier}") }),
      accent: Some(GOLD),
   });
   if let Some(level) = pick(&VERIFICATION, number(&guild, "verification_level")) {
      add("Verification", level);
   }
   if let Some(filter) = pick(&CONTENT_FILTER, number(&guild, "explicit_content_filter")) {
      add("Media filter", filter);
   }
   if let Some(vanity) = word(&guild, "vanity_url_code") {
      add("Invite link", format!("discord.gg/{vanity}"));
   }
   if let Some(locale) = word(&guild, "preferred_locale") {
      add("Language", locale);
   }
   let mut features = guild
      .get("features")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(Value::text)
      .map(|feature| readable_feature(&feature))
      .collect::<Vec<_>>();
   features.sort();
   if !features.is_empty() {
      add("Features", features.join(", "));
   }
   Ok(Info {
      name,
      icon,
      description,
      facts,
      glance,
      features,
   })
}

fn node(tag: Hook, component: &Component) -> Result<Node, String> {
   Node::create(tag.into(), component).map_err(|err| err.name().to_owned())
}

fn text(value: &str, style: TextStyle) -> Result<Node, String> {
   node(Hook::Part, &Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
}

fn button(tag: Hook, label: &str) -> Result<Node, String> {
   node(tag, &Component::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   }))
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: true,
   }
}

struct Parts(Vec<Node>);

impl Parts {
   fn put(&mut self, parent: &Node, child: Node) {
      parent.insert(&child, None);
      self.0.push(child);
   }

   fn column(&mut self, parent: &Node, gap: Space) -> Result<Node, String> {
      let made = node(Hook::Part, &Component::Column(Stack {
         gap,
         align: Align::Stretch,
         wrap: false,
      }))?;
      parent.insert(&made, None);
      Ok(made)
   }

   fn card(&mut self, parent: &Node, title: Option<&str>, accent: Option<u32>) -> Result<Node, String> {
      let made = Node::create_card(Hook::Part.into(), &Card {
         title: title.map(str::to_owned),
         accent,
      })
      .or_else(|_| {
         let fallback = node(Hook::Part, &Component::Column(Stack {
            gap:   Space::Sm,
            align: Align::Stretch,
            wrap:  false,
         }))?;
         if let Some(title) = title {
            let heading = text(title, TextStyle::Heading)?;
            fallback.insert(&heading, None);
            self.0.push(heading);
         }
         Ok::<Node, String>(fallback)
      })?;
      parent.insert(&made, None);
      Ok(made)
   }

   fn stat(&mut self, parent: &Node, glance: &Glance) -> Result<(), String> {
      let made = Node::create_stat(Hook::Part.into(), &Stat {
         label:  glance.label.to_owned(),
         value:  glance.value.clone(),
         hint:   glance.hint.clone(),
         accent: glance.accent,
      });
      match made {
         Ok(tile) => self.put(parent, tile),
         Err(_) => {
            let fallback = self.column(parent, Space::Xs)?;
            self.put(&fallback, text(glance.label, TextStyle::Label)?);
            self.put(&fallback, text(&glance.value, TextStyle::Heading)?);
            if let Some(hint) = &glance.hint {
               self.put(&fallback, text(hint, TextStyle::Muted)?);
            }
            self.0.push(fallback);
         },
      }
      Ok(())
   }

   fn badge(&mut self, parent: &Node, value: &str, color: u32) -> Result<(), String> {
      let made = Node::create_badge(Hook::Part.into(), &Badge {
         text:  value.to_owned(),
         color: Some(color),
      })
      .or_else(|_| text(value, TextStyle::Label))?;
      self.put(parent, made);
      Ok(())
   }

   fn facts(&mut self, parent: &Node, info: &Info, labels: &[&str], title: &str, accent: u32) -> Result<(), String> {
      let picked = info
         .facts
         .iter()
         .filter(|(label, _)| labels.contains(&label.as_str()))
         .collect::<Vec<_>>();
      if picked.is_empty() {
         return Ok(());
      }
      let card = self.card(parent, Some(title), Some(accent))?;
      let grid = node(Hook::Part, &Component::Row(stack(Space::Lg, Align::Start)))?;
      for (label, value) in picked {
         let cell = self.column(&grid, Space::Xs)?;
         self.put(&cell, text(label, TextStyle::Muted)?);
         self.put(&cell, text(value, TextStyle::Label)?);
         self.0.push(cell);
      }
      self.put(&card, grid);
      self.0.push(card);
      Ok(())
   }
}

fn show(id: u64, info: &Info) -> Result<(), String> {
   let root = node(Hook::Part, &Component::Column(stack(Space::Lg, Align::Stretch)))?;
   let mut parts = Parts(Vec::new());
   let header = parts.card(&root, None, Some(VIOLET))?;
   let head = node(Hook::Part, &Component::Row(stack(Space::Md, Align::Center)))?;
   if let Some(icon) = &info.icon {
      parts.put(&head, node(Hook::Part, &Component::Image(Image {
         url:    icon.clone(),
         width:  64,
         height: 64,
      }))?);
   }
   let words = parts.column(&head, Space::Xs)?;
   parts.put(&words, text(&info.name, TextStyle::Heading)?);
   if let Some(description) = &info.description {
      parts.put(&words, text(description, TextStyle::Muted)?);
   }
   parts.0.push(words);
   parts.put(&header, head);
   parts.0.push(header);
   if !info.glance.is_empty() {
      let tiles = node(Hook::Part, &Component::Row(stack(Space::Sm, Align::Start)))?;
      for glance in &info.glance {
         parts.stat(&tiles, glance)?;
      }
      parts.put(&root, tiles);
   }
   parts.facts(&root, info, &DETAIL_LABELS, "Details", VIOLET)?;
   parts.facts(&root, info, &SAFETY_LABELS, "Safety", GREEN)?;
   if !info.features.is_empty() {
      let card = parts.card(&root, Some("Features"), Some(BLUE))?;
      let chips = node(Hook::Part, &Component::Row(stack(Space::Xs, Align::Center)))?;
      for feature in &info.features {
         parts.badge(&chips, feature, BLUE)?;
      }
      parts.put(&card, chips);
      parts.0.push(card);
   }
   let buttons = node(Hook::Part, &Component::Row(stack(Space::Sm, Align::Center)))?;
   for (tag, label) in [(Hook::CopyId, "Copy server ID"), (Hook::CopyAll, "Copy all info")] {
      parts.put(&buttons, button(tag, label)?);
   }
   parts.put(&root, buttons);
   let summary = std::iter::once(info.name.clone())
      .chain(info.facts.iter().map(|(label, value)| format!("{label}: {value}")))
      .collect::<Vec<_>>()
      .join("\n");
   let mounted = open_page(&format!("About {}", info.name), &root).map_err(|err| err.name().to_owned())?;
   let mut nodes = parts.0;
   nodes.push(root);
   PAGE.set(Some(Page {
      _mounted: mounted,
      _nodes: nodes,
      id,
      summary,
   }));
   Ok(())
}

async fn open(id: u64) {
   toast("Loading server info");
   match gather(id).await {
      Ok(info) => {
         if let Err(err) = show(id, &info) {
            write(Level::Warn, &format!("server-info: {err}"));
            toast("The server info page could not be opened");
         }
      },
      Err(reason) => toast(&reason),
   }
}

fn row() -> Choice {
   Choice {
      label:  "Server info".to_owned(),
      icon:   Some(Icon::Mana("CircleInformation".to_owned())),
      danger: false,
   }
}

struct ServerInfo;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read],
   description: "Adds a Server info row that shows a server's owner, age, members, boosts and more",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for ServerInfo {
   async fn init() -> Result<(), String> {
      let entry = MenuAction {
         row:         row(),
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let action = match add_menu_action(Hook::Open.into(), MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(Hook::Open.into(), &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open(id).await;
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         return;
      }
      PAGE.with_borrow(|page| {
         let Some(page) = page else {
            return;
         };
         match tag {
            Hook::CopyId => {
               copy(&page.id.to_string());
               toast("Server ID copied");
            },
            Hook::CopyAll => {
               copy(&page.summary);
               toast("Server info copied");
            },
            _ => {},
         }
      });
   }
}
