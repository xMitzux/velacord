use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   past::{
      self,
      Cell,
      Table,
   },
   rest,
   screen::{
      self,
      Shown,
   },
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Part,
      Picture,
      Stack,
      Stat,
      Touch,
      Words,
   },
};

const VIOLET: u32 = 0x7C5CF6;
const GREEN: u32 = 0x57F287;
const BLUE: u32 = 0x5B8DEF;
const GOLD: u32 = 0xF6C453;
const DETAIL_LABELS: [&str; 6] = [
   "Server ID",
   "Owner",
   "Created",
   "You joined",
   "Invite link",
   "Language",
];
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
   _mounted: Shown,
   _nodes:   Vec<Node>,
   id:       u64,
   summary:  String,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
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
   Some(format!(
      "{day} {} {year}",
      MONTHS.get(month.checked_sub(1)?)?
   ))
}

fn first_text(rows: &Table) -> Option<String> {
   match rows.rows.first()?.first()? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn stored(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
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

async fn fetch(path: String) -> Result<Tree, String> {
   let response = rest::get(path).await.map_err(|err| {
      match err {
         Trouble::NotReady => "Discord is still starting. Try again in a moment.",
         Trouble::Offline => "Discord could not be reached.",
         _ => "That server could not be found.",
      }
      .to_owned()
   })?;
   match response.status {
      200 => {
         response
            .body
            .tree()
            .ok_or_else(|| "Discord sent something unexpected.".to_owned())
      },
      403 | 404 => Err("You can't see this server's details.".to_owned()),
      429 => Err("Discord asked to slow down. Try again in a few seconds.".to_owned()),
      _ => {
         Err("Discord couldn't load this server's details right now. Try again later.".to_owned())
      },
   }
}

fn count(value: Option<Tree>) -> usize {
   value.map(|list| list.items().len()).unwrap_or(0)
}

fn number(guild: &Tree, key: &str) -> Option<u64> {
   guild.field(key).and_then(|value| value.as_id())
}

fn word(guild: &Tree, key: &str) -> Option<String> {
   guild
      .field(key)
      .and_then(|value| value.as_text())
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
   if let Some(me) = app::me()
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
      let online = present
         .map(|online| format!(", {online} online"))
         .unwrap_or_default();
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
               .filter(|channel| channel.id("type").is_some_and(|kind| kinds.contains(&kind)))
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
      Err(err) => app::note(&format!("server-info: channels: {err}")),
   }
   let roles = count(guild.at("roles"));
   add("Roles", roles.to_string());
   glance.push(Glance {
      label:  "Roles",
      value:  roles.to_string(),
      hint:   None,
      accent: Some(VIOLET),
   });
   let (emojis, stickers) = (count(guild.at("emojis")), count(guild.at("stickers")));
   add(
      "Emojis and stickers",
      format!("{emojis} emojis, {stickers} stickers"),
   );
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
      value:  if boosts == 0 {
         "\u{2014}".to_owned()
      } else {
         boosts.to_string()
      },
      hint:   Some(if tier == 0 {
         "no boost level yet".to_owned()
      } else {
         format!("level {tier}")
      }),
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
      .list("features")
      .iter()
      .filter_map(Tree::as_text)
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

fn node(tag: Hook, component: &Part) -> Result<Node, String> {
   Node::new(tag.into(), component).map_err(|err| err.name().to_owned())
}

fn text(value: &str, style: Lettering) -> Result<Node, String> {
   node(
      Hook::Part,
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
}

fn button(tag: Hook, label: &str) -> Result<Node, String> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     ButtonLook::Second,
         active:   false,
         disabled: false,
      }),
   )
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wraps: true,
   }
}

struct Parts(Vec<Node>);

impl Parts {
   fn put(&mut self, parent: &Node, child: Node) {
      parent.put(&child, None);
      self.0.push(child);
   }

   fn column(&mut self, parent: &Node, gap: Gap) -> Result<Node, String> {
      let made = node(
         Hook::Part,
         &Part::Column(Stack {
            gap,
            align: Align::Stretch,
            wraps: false,
         }),
      )?;
      parent.put(&made, None);
      Ok(made)
   }

   fn card(
      &mut self,
      parent: &Node,
      title: Option<&str>,
      accent: Option<u32>,
   ) -> Result<Node, String> {
      let made = Node::new(
         Hook::Part.into(),
         &Part::Card(Card {
            title: title.map(str::to_owned),
            edge:  accent,
         }),
      )
      .or_else(|_| {
         let fallback = node(
            Hook::Part,
            &Part::Column(Stack {
               gap:   Gap::Small,
               align: Align::Stretch,
               wraps: false,
            }),
         )?;
         if let Some(title) = title {
            let heading = text(title, Lettering::Title)?;
            fallback.put(&heading, None);
            self.0.push(heading);
         }
         Ok::<Node, String>(fallback)
      })?;
      parent.put(&made, None);
      Ok(made)
   }

   fn stat(&mut self, parent: &Node, glance: &Glance) -> Result<(), String> {
      let made = Node::new(
         Hook::Part.into(),
         &Part::Stat(Stat {
            label: glance.label.to_owned(),
            value: glance.value.clone(),
            hint:  glance.hint.clone(),
            color: glance.accent,
         }),
      );
      match made {
         Ok(tile) => self.put(parent, tile),
         Err(_) => {
            let fallback = self.column(parent, Gap::Tiny)?;
            self.put(&fallback, text(glance.label, Lettering::Label)?);
            self.put(&fallback, text(&glance.value, Lettering::Title)?);
            if let Some(hint) = &glance.hint {
               self.put(&fallback, text(hint, Lettering::Quiet)?);
            }
            self.0.push(fallback);
         },
      }
      Ok(())
   }

   fn badge(&mut self, parent: &Node, value: &str, color: u32) -> Result<(), String> {
      let made = Node::new(
         Hook::Part.into(),
         &Part::Badge(Badge {
            text:  value.to_owned(),
            color: Some(color),
         }),
      )
      .or_else(|_| text(value, Lettering::Label))?;
      self.put(parent, made);
      Ok(())
   }

   fn facts(
      &mut self,
      parent: &Node,
      info: &Info,
      labels: &[&str],
      title: &str,
      accent: u32,
   ) -> Result<(), String> {
      let picked = info
         .facts
         .iter()
         .filter(|(label, _)| labels.contains(&label.as_str()))
         .collect::<Vec<_>>();
      if picked.is_empty() {
         return Ok(());
      }
      let card = self.card(parent, Some(title), Some(accent))?;
      let grid = node(Hook::Part, &Part::Row(stack(Gap::Large, Align::Start)))?;
      for (label, value) in picked {
         let cell = self.column(&grid, Gap::Tiny)?;
         self.put(&cell, text(label, Lettering::Quiet)?);
         self.put(&cell, text(value, Lettering::Label)?);
         self.0.push(cell);
      }
      self.put(&card, grid);
      self.0.push(card);
      Ok(())
   }
}

fn show(id: u64, info: &Info) -> Result<(), String> {
   let root = node(Hook::Part, &Part::Column(stack(Gap::Large, Align::Stretch)))?;
   let mut parts = Parts(Vec::new());
   let header = parts.card(&root, None, Some(VIOLET))?;
   let head = node(Hook::Part, &Part::Row(stack(Gap::Medium, Align::Middle)))?;
   if let Some(icon) = &info.icon {
      parts.put(
         &head,
         node(
            Hook::Part,
            &Part::Picture(Picture {
               url:    icon.clone(),
               width:  64,
               height: 64,
            }),
         )?,
      );
   }
   let words = parts.column(&head, Gap::Tiny)?;
   parts.put(&words, text(&info.name, Lettering::Title)?);
   if let Some(description) = &info.description {
      parts.put(&words, text(description, Lettering::Quiet)?);
   }
   parts.0.push(words);
   parts.put(&header, head);
   parts.0.push(header);
   if !info.glance.is_empty() {
      let tiles = node(Hook::Part, &Part::Row(stack(Gap::Small, Align::Start)))?;
      for glance in &info.glance {
         parts.stat(&tiles, glance)?;
      }
      parts.put(&root, tiles);
   }
   parts.facts(&root, info, &DETAIL_LABELS, "Details", VIOLET)?;
   parts.facts(&root, info, &SAFETY_LABELS, "Safety", GREEN)?;
   if !info.features.is_empty() {
      let card = parts.card(&root, Some("Features"), Some(BLUE))?;
      let chips = node(Hook::Part, &Part::Row(stack(Gap::Tiny, Align::Middle)))?;
      for feature in &info.features {
         parts.badge(&chips, feature, BLUE)?;
      }
      parts.put(&card, chips);
      parts.0.push(card);
   }
   let buttons = node(Hook::Part, &Part::Row(stack(Gap::Small, Align::Middle)))?;
   for (tag, label) in [
      (Hook::CopyId, "Copy server ID"),
      (Hook::CopyAll, "Copy all info"),
   ] {
      parts.put(&buttons, button(tag, label)?);
   }
   parts.put(&root, buttons);
   let summary = std::iter::once(info.name.clone())
      .chain(
         info
            .facts
            .iter()
            .map(|(label, value)| format!("{label}: {value}")),
      )
      .collect::<Vec<_>>()
      .join("\n");
   let mounted = screen::open_page(&format!("About {}", info.name), &root)
      .map_err(|err| err.name().to_owned())?;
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
   screen::toast("Loading server info");
   match gather(id).await {
      Ok(info) => {
         if let Err(err) = show(id, &info) {
            app::warn(&format!("server-info: {err}"));
            screen::toast("The server info page could not be opened");
         }
      },
      Err(reason) => screen::toast(&reason),
   }
}

fn row() -> Choice {
   Choice {
      label:  "Server info".to_owned(),
      icon:   Some(Icon::Named("CircleInformation".to_owned())),
      danger: false,
   }
}

struct ServerInfo;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Adds a Server info row that shows a server's owner, age, members, boosts and more",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for ServerInfo {
   async fn start() -> Result<(), String> {
      let entry = Row {
         face:       row(),
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let action = match menus::add(Hook::Open, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(Hook::Open, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      open(id).await;
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         return;
      }
      PAGE.with_borrow(|page| {
         let Some(page) = page else {
            return;
         };
         match tag {
            Hook::CopyId => {
               screen::copy(&page.id.to_string());
               screen::toast("Server ID copied");
            },
            Hook::CopyAll => {
               screen::copy(&page.summary);
               screen::toast("Server info copied");
            },
            _ => {},
         }
      });
   }
}
