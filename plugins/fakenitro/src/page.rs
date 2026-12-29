use std::cell::RefCell;

use velacord_sdk::{
   ToJson as _,
   app,
   build,
   menus::Choice,
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Badge,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Picture,
      Touch,
   },
};

use super::{
   Hook,
   catalog::{
      self,
      Entry,
      Kind,
   },
   codes::{
      Look,
      NameStyle,
      Nameplate,
      is_picture,
      visible,
   },
};

const ROOT: u32 = 0;
const SAVE: u32 = 1;
const REMOVE: u32 = 2;
const MAIN: u32 = 3;
const SECOND: u32 = 4;
const FONT: u32 = 5;
const EFFECT: u32 = 6;
const NAME_COLORS: u32 = 7;
const KIND: u32 = 8;
const SEARCH: u32 = 9;
const NO_ITEM: u32 = 10;
const AVATAR: u32 = 11;
const BANNER: u32 = 12;
const ROWS: u32 = 100;

const LIST_CAP: usize = 20;
const LONGEST_BIO: usize = 190;
const USUAL: &str = "usual";
const WHITE: u32 = 0xFF_FFFF;

const FONTS: [(u32, &str); 14] = [
   (11, "gg sans"),
   (12, "Tempo"),
   (3, "Sakura"),
   (4, "Jellybean"),
   (6, "Modern"),
   (7, "Medieval"),
   (8, "8Bit"),
   (10, "Vampyre"),
   (1, "Bangers"),
   (5, "Compagnon"),
   (13, "Monkey Bars"),
   (14, "Mainframe"),
   (15, "Headbang"),
   (16, "Journal"),
];

const EFFECTS: [(u32, &str, usize); 7] = [
   (1, "Solid", 1),
   (2, "Gradient", 2),
   (3, "Neon", 1),
   (4, "Toon", 1),
   (5, "Pop", 1),
   (6, "Gummy", 5),
   (7, "Prism", 5),
];

struct Page {
   _mounted: Shown,
   summary:  Node,
   lines:    Option<Node>,
   holder:   Node,
   list:     Option<Node>,
}

#[derive(Default)]
struct Draft {
   look:        Look,
   bio:         String,
   main:        Option<u32>,
   second:      Option<u32>,
   font:        Option<u32>,
   effect:      Option<u32>,
   name_colors: Vec<u32>,
   odd_avatar:  bool,
   odd_banner:  bool,
   kind:        Option<Kind>,
   query:       String,
   entries:     Option<Vec<Entry>>,
   failed:      bool,
   shown:       Vec<u64>,
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static DRAFT: RefCell<Draft> = RefCell::new(Draft::default());
}

pub fn color(text: &str) -> Option<u32> {
   let digits = text.trim().trim_start_matches('#');
   let fits = digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
   fits.then(|| u32::from_str_radix(digits, 16).ok()).flatten()
}

pub fn picture_id(link: &str) -> Option<String> {
   let link = link.trim();
   let link = link
      .strip_prefix("https://")
      .or_else(|| link.strip_prefix("http://"))
      .unwrap_or(link);
   let path = ["i.imgur.com/", "www.imgur.com/", "imgur.com/"]
      .iter()
      .find_map(|host| link.strip_prefix(host))?;
   let name = path.split(['?', '#']).next()?;
   let id = name.split_once('.').map_or(name, |(id, _)| id);
   is_picture(id).then(|| id.to_owned())
}

fn picture_link(id: Option<&String>) -> String {
   id.map(|id| format!("https://i.imgur.com/{id}"))
      .unwrap_or_default()
}

fn hex(color: u32) -> String {
   format!("#{color:06x}")
}

fn pair(main: Option<u32>, second: Option<u32>) -> Option<(u32, u32)> {
   let first = main.or(second)?;
   Some((first, second.unwrap_or(first)))
}

fn name_style(font: Option<u32>, effect: Option<u32>, colors: &[u32]) -> Option<NameStyle> {
   let font = font?;
   let effect = effect.unwrap_or(EFFECTS[0].0);
   let most = EFFECTS
      .iter()
      .find(|(id, ..)| *id == effect)
      .map_or(1, |&(_, _, most)| most);
   let mut colors = colors.iter().copied().take(most).collect::<Vec<_>>();
   let last = colors.last().copied().unwrap_or(WHITE);
   colors.resize(colors.len().max(most.min(2)), last);
   Some(NameStyle {
      font,
      effect,
      colors,
   })
}

impl Draft {
   const fn kind(&self) -> Kind {
      match self.kind {
         Some(kind) => kind,
         None => Kind::Decoration,
      }
   }

   const fn chosen(&self, kind: Kind) -> Option<u64> {
      match kind {
         Kind::Decoration => self.look.decoration,
         Kind::Effect => self.look.effect,
         Kind::Frame => self.look.frame,
         Kind::Nameplate => {
            match &self.look.nameplate {
               Some(plate) => Some(plate.sku),
               None => None,
            }
         },
      }
   }

   fn pick(&mut self, kind: Kind, sku: Option<u64>) {
      match kind {
         Kind::Decoration => self.look.decoration = sku,
         Kind::Effect => self.look.effect = sku,
         Kind::Frame => self.look.frame = sku,
         Kind::Nameplate => {
            self.look.nameplate = sku.and_then(|sku| {
               let palette = self
                  .entries
                  .as_ref()?
                  .iter()
                  .find(|entry| entry.sku == sku)?
                  .palette
                  .clone()?;
               Some(Nameplate { sku, palette })
            });
         },
      }
   }

   fn settle(&mut self) {
      self.look.colors = pair(self.main, self.second);
      self.look.name_style = name_style(self.font, self.effect, &self.name_colors);
   }

   fn new_bio(&self) -> String {
      with_code(&self.bio, &self.look)
   }
}

fn with_code(bio: &str, look: &Look) -> String {
   let mut text = visible(bio);
   text.push_str(&look.write());
   text
}

fn tag(number: u32) -> u32 {
   Hook::Page(number).into()
}

fn input(number: u32, initial: &str, placeholder: &str, style: InputLook) -> Option<Node> {
   Node::new(
      tag(number),
      &Part::Input(Input {
         text:       initial.to_owned(),
         hint:       placeholder.to_owned(),
         look:       style,
         many_lines: false,
      }),
   )
   .ok()
}

fn labelled(parent: &Node, label: &str, control: Option<Node>) {
   let (Some(group), Some(control)) = (build::column(0, Gap::Tiny), control) else {
      return;
   };
   build::add(&group, build::text(label, Lettering::Label));
   group.put(&control, None);
   parent.put(&group, None);
}

fn entry(value: String, label: &str) -> Offer {
   Offer {
      value,
      label: label.to_owned(),
   }
}

fn font_picker(chosen: Option<u32>) -> Pick {
   let fonts = FONTS.iter().map(|(id, name)| entry(id.to_string(), name));
   Pick {
      offers: std::iter::once(entry(USUAL.to_owned(), "No name style"))
         .chain(fonts)
         .collect(),
      chosen: Some(chosen.map_or_else(|| USUAL.to_owned(), |id| id.to_string())),
   }
}

fn effect_picker(chosen: Option<u32>) -> Pick {
   Pick {
      offers: EFFECTS
         .iter()
         .map(|(id, name, _)| entry(id.to_string(), name))
         .collect(),
      chosen: Some(chosen.unwrap_or(EFFECTS[0].0).to_string()),
   }
}

fn kind_picker(chosen: Kind) -> Pick {
   Pick {
      offers: Kind::ALL
         .iter()
         .map(|kind| entry(kind.key().to_owned(), kind.label()))
         .collect(),
      chosen: Some(chosen.key().to_owned()),
   }
}

fn sample(color: u32) -> Option<Node> {
   Node::new(
      0,
      &Part::Badge(Badge {
         text:  hex(color),
         color: Some(color),
      }),
   )
   .ok()
}

fn summary_lines(draft: &Draft) -> Vec<(String, Vec<u32>)> {
   let none = "none";
   let mut lines = vec![
      match draft.look.colors {
         Some((main, second)) => ("Profile colors:".to_owned(), vec![main, second]),
         None => (format!("Profile colors: {none}"), Vec::new()),
      },
      match &draft.look.name_style {
         Some(style) => {
            let font = FONTS
               .iter()
               .find(|(id, _)| *id == style.font)
               .map_or("chosen", |(_, name)| name);
            let effect = EFFECTS
               .iter()
               .find(|(id, ..)| *id == style.effect)
               .map_or("chosen", |(_, name, _)| name);
            (
               format!("Name style: {font}, {effect}"),
               style.colors.clone(),
            )
         },
         None => (format!("Name style: {none}"), Vec::new()),
      },
   ];
   for (kind, label) in [
      (Kind::Decoration, "Decoration"),
      (Kind::Nameplate, "Nameplate"),
      (Kind::Effect, "Effect"),
      (Kind::Frame, "Frame"),
   ] {
      let name = draft.chosen(kind).map_or(none, |sku| {
         draft
            .entries
            .as_ref()
            .and_then(|entries| entries.iter().find(|entry| entry.sku == sku))
            .map_or("chosen", |entry| entry.name.as_str())
      });
      lines.push((format!("{label}: {name}"), Vec::new()));
   }
   for (label, id, odd) in [
      ("Avatar", &draft.look.avatar, draft.odd_avatar),
      ("Banner", &draft.look.banner, draft.odd_banner),
   ] {
      let state = if odd {
         "this isn't an Imgur picture link"
      } else if id.is_some() {
         "from Imgur"
      } else {
         none
      };
      lines.push((format!("{label}: {state}"), Vec::new()));
   }
   lines
}

fn build_summary(draft: &Draft) -> Option<Node> {
   let column = build::column(0, Gap::Tiny)?;
   for (line, colors) in summary_lines(draft) {
      let row = build::row(0, Gap::Small)?;
      build::add(&row, build::text(&line, Lettering::Normal));
      for color in colors {
         build::add(&row, sample(color));
      }
      column.put(&row, None);
   }
   let used = draft.new_bio().chars().count();
   let room = format!("Your bio will use {used} of {LONGEST_BIO} characters");
   build::add(&column, build::text(&room, Lettering::Quiet));
   Some(column)
}

fn picture(entry: &Entry) -> Option<Node> {
   let url = entry.picture.clone()?;
   let (width, height) = match entry.kind {
      Kind::Decoration => (48, 48),
      Kind::Nameplate => (128, 24),
      Kind::Effect | Kind::Frame => (32, 63),
   };
   Node::new(0, &Part::Picture(Picture { url, width, height })).ok()
}

fn build_list(draft: &mut Draft) -> Option<Node> {
   let list = build::column(0, Gap::Small)?;
   draft.shown.clear();
   let Some(entries) = &draft.entries else {
      let line = if draft.failed {
         "Discord didn't send the items. Close this window and open it again."
      } else {
         "Loading the items from Discord"
      };
      build::add(&list, build::text(line, Lettering::Quiet));
      return Some(list);
   };
   let kind = draft.kind();
   let chosen = draft.chosen(kind);
   let query = draft.query.trim().to_lowercase();
   let found = entries
      .iter()
      .filter(|entry| entry.kind == kind)
      .filter(|entry| query.is_empty() || entry.name.to_lowercase().contains(&query))
      .collect::<Vec<_>>();
   if found.is_empty() {
      build::add(
         &list,
         build::text("Nothing matches your search", Lettering::Quiet),
      );
   }
   for (index, entry) in (0u32..).zip(found.iter().take(LIST_CAP)) {
      draft.shown.push(entry.sku);
      let row = build::row(0, Gap::Small)?;
      let (label, style) = if Some(entry.sku) == chosen {
         ("Chosen", ButtonLook::Main)
      } else {
         ("Choose", ButtonLook::Second)
      };
      build::add(&row, build::button(tag(ROWS + index), label, style));
      build::add(&row, picture(entry));
      build::add(&row, build::text(&entry.name, Lettering::Normal));
      list.put(&row, None);
   }
   if found.len() > LIST_CAP {
      let more = format!("{} more, search to find them", found.len() - LIST_CAP);
      build::add(&list, build::text(&more, Lettering::Quiet));
   }
   Some(list)
}

fn swap(place: &Node, old: &mut Option<Node>, fresh: Option<Node>) {
   let Some(fresh) = fresh else {
      return;
   };
   if let Some(old) = old.take() {
      place.take(&old);
   }
   place.put(&fresh, None);
   *old = Some(fresh);
}

fn refresh(items_too: bool) {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page else {
         return;
      };
      DRAFT.with_borrow_mut(|draft| {
         draft.settle();
         swap(&page.summary, &mut page.lines, build_summary(draft));
         if items_too {
            swap(&page.holder, &mut page.list, build_list(draft));
         }
      });
   });
}

fn build(draft: &Draft) -> Option<Page> {
   let root = build::column(tag(ROOT), Gap::Medium)?;
   let body = build::scroll()?;
   let page = build::column(0, Gap::Medium)?;

   let yours = build::card(Some("Your extras"), None)?;
   build::add(
      &yours,
      build::text(
         "People with a plugin that reads them see your extras. Everyone else sees your normal profile.",
         Lettering::Quiet,
      ),
   );
   let summary = build::column(0, Gap::None)?;
   yours.put(&summary, None);
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(tag(SAVE), "Save to my bio", ButtonLook::Main),
   );
   build::add(
      &actions,
      build::button(tag(REMOVE), "Remove from my bio", ButtonLook::Second),
   );
   yours.put(&actions, None);
   page.put(&yours, None);

   let colors = build::card(Some("Profile colors"), None)?;
   let text = |color: Option<u32>| color.map(hex).unwrap_or_default();
   labelled(
      &colors,
      "Upper color",
      input(MAIN, &text(draft.main), "#5865f2", InputLook::Normal),
   );
   labelled(
      &colors,
      "Lower color",
      input(SECOND, &text(draft.second), "#eb459e", InputLook::Normal),
   );
   build::add(
      &colors,
      build::text("Leave both empty for no colors", Lettering::Quiet),
   );
   page.put(&colors, None);

   let name = build::card(Some("Name style"), None)?;
   labelled(
      &name,
      "Font",
      Node::new(tag(FONT), &Part::Dropdown(font_picker(draft.font))).ok(),
   );
   labelled(
      &name,
      "Effect",
      Node::new(tag(EFFECT), &Part::Dropdown(effect_picker(draft.effect))).ok(),
   );
   let list = draft
      .name_colors
      .iter()
      .map(|&color| hex(color))
      .collect::<Vec<_>>()
      .join(", ");
   labelled(
      &name,
      "Colors",
      input(NAME_COLORS, &list, "#2aaeb6, #ffc340", InputLook::Normal),
   );
   build::add(
      &name,
      build::text(
         "Gradient takes 2 colors, Gummy and Prism up to 5, the others 1",
         Lettering::Quiet,
      ),
   );
   page.put(&name, None);

   let pictures = build::card(Some("Avatar and banner"), None)?;
   labelled(
      &pictures,
      "Imgur link for your avatar",
      input(
         AVATAR,
         &picture_link(draft.look.avatar.as_ref()),
         "https://i.imgur.com/abc1234.gif",
         InputLook::Normal,
      ),
   );
   labelled(
      &pictures,
      "Imgur link for your banner",
      input(
         BANNER,
         &picture_link(draft.look.banner.as_ref()),
         "https://i.imgur.com/abc1234.gif",
         InputLook::Normal,
      ),
   );
   build::add(
      &pictures,
      build::text(
         "Only people who turned on \"Show custom avatars and banners\" see them. Albums don't work, use the link of one picture.",
         Lettering::Quiet,
      ),
   );
   page.put(&pictures, None);

   let items = build::card(Some("Decoration, nameplate, effect and frame"), None)?;
   build::add(
      &items,
      Node::new(tag(KIND), &Part::Segments(kind_picker(draft.kind()))).ok(),
   );
   build::add(
      &items,
      input(SEARCH, "", "Search by name", InputLook::Search),
   );
   let none = build::row(0, Gap::Small)?;
   build::add(
      &none,
      build::button(tag(NO_ITEM), "Choose none", ButtonLook::Second),
   );
   items.put(&none, None);
   let holder = build::column(0, Gap::None)?;
   items.put(&holder, None);
   page.put(&items, None);

   body.put(&page, None);
   root.put(&body, None);
   let dialog = Dialog {
      title:    "Profile extras".to_owned(),
      subtitle: Some("Hidden in your bio, nothing changes until you save".to_owned()),
      size:     DialogSize::Side,
   };
   let mounted = screen::open_dialog(&dialog, &root, None).ok()?;
   Some(Page {
      _mounted: mounted,
      summary,
      lines: None,
      holder,
      list: None,
   })
}

async fn own_bio() -> Option<String> {
   let me = app::me()?;
   let response = rest::get(format!("/users/{me}/profile")).await.ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   let profile = response.body.tree()?.at("user_profile")?;
   Some(profile.text("bio").unwrap_or_default())
}

pub async fn open() {
   let Some(bio) = own_bio().await else {
      screen::toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let look = Look::read(&[&bio]);
   DRAFT.with_borrow_mut(|draft| {
      let entries = draft.entries.take();
      let style = look.name_style.clone();
      *draft = Draft {
         main: look.colors.map(|(main, _)| main),
         second: look.colors.map(|(_, second)| second),
         font: style.as_ref().map(|style| style.font),
         effect: style.as_ref().map(|style| style.effect),
         name_colors: style.map(|style| style.colors).unwrap_or_default(),
         look,
         bio,
         entries,
         ..Draft::default()
      };
   });
   let Some(page) = DRAFT.with_borrow(build) else {
      screen::toast("The window couldn't be opened");
      return;
   };
   let old = PAGE.with_borrow_mut(|open| open.replace(page));
   drop(old);
   refresh(true);
   if DRAFT.with_borrow(|draft| draft.entries.is_some()) {
      return;
   }
   let entries = catalog::load().await;
   DRAFT.with_borrow_mut(|draft| {
      draft.failed = entries.is_none();
      draft.entries = entries;
   });
   refresh(true);
}

fn answer(status: u16, body: &str) -> &'static str {
   let body = body.to_lowercase();
   if body.contains("captcha") {
      "Discord wants a captcha first. Change your bio once in Settings, then try again."
   } else if status == 429 {
      "Discord says you're changing your profile too fast. Wait a few minutes."
   } else if body.contains("bio") {
      "Discord didn't accept the new bio. It may be too long."
   } else {
      "Discord didn't accept the change. Try again in a moment."
   }
}

async fn put(bio: String) -> bool {
   let sent = rest::send(
      Method::Patch,
      "/users/@me/profile".to_owned(),
      Some(format!("{{\"bio\":{}}}", bio.to_json())),
   )
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => true,
      Ok(response) => {
         app::warn(&format!(
            "saving the bio: Discord answered {}",
            response.status
         ));
         screen::toast(answer(response.status, &response.body.text()));
         false
      },
      Err(err) => {
         app::warn(&format!("saving the bio: {}", err.name()));
         screen::toast("Couldn't reach Discord");
         false
      },
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

async fn save(remove: bool) {
   let Some(bio) = own_bio().await else {
      screen::toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let look = if remove {
      Look::default()
   } else {
      DRAFT.with_borrow(|draft| draft.look.clone())
   };
   let fresh = with_code(&bio, &look);
   if fresh == bio {
      screen::toast(if remove {
         "There are no extras in your bio"
      } else {
         "Your bio already has these extras"
      });
      return;
   }
   let length = fresh.chars().count();
   if length > LONGEST_BIO {
      screen::toast(&format!(
         "Your bio would be {} characters too long. Shorten your text or choose fewer extras.",
         length - LONGEST_BIO
      ));
      return;
   }
   if !remove {
      let picked = screen::ask(
         Some("Save to your Discord bio?".to_owned()),
         Some(
            "This adds invisible characters to the end of your real bio. Your text stays the same, and you can remove them here at any time."
               .to_owned(),
         ),
         vec![row("Save"), row("Cancel")],
      )
      .await;
      if picked != Some(0) {
         return;
      }
   }
   if !put(fresh.clone()).await {
      return;
   }
   DRAFT.with_borrow_mut(|draft| draft.bio = fresh);
   refresh(false);
   screen::toast(if remove {
      "Removed your extras from your bio"
   } else {
      "Saved to your bio"
   });
}

fn colors_in(text: &str) -> Vec<u32> {
   text.split([',', ' ']).filter_map(color).take(5).collect()
}

pub async fn event(number: u32, event: Touch) {
   match (number, event) {
      (ROOT, Touch::Closed) => {
         let old = PAGE.with_borrow_mut(Option::take);
         drop(old);
      },
      (SAVE, Touch::Pressed) => save(false).await,
      (REMOVE, Touch::Pressed) => save(true).await,
      (MAIN, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| draft.main = color(&text));
         refresh(false);
      },
      (SECOND, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| draft.second = color(&text));
         refresh(false);
      },
      (FONT, Touch::Typed(choice)) => {
         DRAFT.with_borrow_mut(|draft| draft.font = choice.parse().ok());
         refresh(false);
      },
      (EFFECT, Touch::Typed(choice)) => {
         DRAFT.with_borrow_mut(|draft| draft.effect = choice.parse().ok());
         refresh(false);
      },
      (AVATAR, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| {
            draft.look.avatar = picture_id(&text);
            draft.odd_avatar = draft.look.avatar.is_none() && !text.trim().is_empty();
         });
         refresh(false);
      },
      (BANNER, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| {
            draft.look.banner = picture_id(&text);
            draft.odd_banner = draft.look.banner.is_none() && !text.trim().is_empty();
         });
         refresh(false);
      },
      (NAME_COLORS, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| draft.name_colors = colors_in(&text));
         refresh(false);
      },
      (KIND, Touch::Typed(key)) => {
         DRAFT.with_borrow_mut(|draft| draft.kind = Kind::from_key(&key));
         refresh(true);
      },
      (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
         DRAFT.with_borrow_mut(|draft| draft.query = text);
         refresh(true);
      },
      (NO_ITEM, Touch::Pressed) => {
         DRAFT.with_borrow_mut(|draft| draft.pick(draft.kind(), None));
         refresh(true);
      },
      (row, Touch::Pressed) if row >= ROWS => {
         DRAFT.with_borrow_mut(|draft| {
            let picked = usize::try_from(row - ROWS)
               .ok()
               .and_then(|index| draft.shown.get(index).copied());
            if picked.is_some() {
               draft.pick(draft.kind(), picked);
            }
         });
         refresh(true);
      },
      _ => {},
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Draft,
      Look,
      color,
      colors_in,
      name_style,
      pair,
      picture_id,
      summary_lines,
      with_code,
   };

   #[test]
   fn colors_are_read_with_and_without_the_sign() {
      assert_eq!(color(" #5865F2 "), Some(0x58_65F2));
      assert_eq!(color("eb459e"), Some(0xEB_459E));
      assert_eq!(color("#fff"), None);
      assert_eq!(color(""), None);
      assert_eq!(colors_in("#2aaeb6, #ffc340 nope"), vec![
         0x2A_AEB6, 0xFF_C340
      ]);
   }

   #[test]
   fn only_links_to_one_imgur_picture_count() {
      for link in [
         "https://i.imgur.com/bYGGXnq.gif",
         " http://imgur.com/bYGGXnq ",
         "i.imgur.com/bYGGXnq.png?1",
         "https://www.imgur.com/bYGGXnq",
      ] {
         assert_eq!(picture_id(link).as_deref(), Some("bYGGXnq"), "{link}");
      }
      for link in [
         "",
         "bYGGXnq",
         "https://imgur.com/a/bYGGXnq",
         "https://imgur.com/gallery/bYGGXnq",
         "https://example.com/i.imgur.com/bYGGXnq.gif",
         "https://i.imgur.com.example.com/bYGGXnq.gif",
      ] {
         assert_eq!(picture_id(link), None, "{link}");
      }
   }

   #[test]
   fn one_color_is_enough() {
      assert_eq!(pair(Some(1), None), Some((1, 1)));
      assert_eq!(pair(None, Some(2)), Some((2, 2)));
      assert_eq!(pair(None, None), None);
   }

   #[test]
   fn a_name_style_gets_the_colors_its_effect_needs() {
      assert_eq!(name_style(None, Some(2), &[1]), None);
      assert_eq!(name_style(Some(7), None, &[1, 2]).unwrap().colors, vec![1]);
      assert_eq!(name_style(Some(7), Some(2), &[1]).unwrap().colors, vec![
         1, 1
      ]);
      assert_eq!(
         name_style(Some(7), Some(7), &[1, 2, 3]).unwrap().colors,
         vec![1, 2, 3]
      );
      assert_eq!(name_style(Some(7), Some(1), &[]).unwrap().colors, vec![
         0xFF_FFFF
      ]);
   }

   #[test]
   fn the_summary_always_has_the_same_height() {
      let mut draft = Draft::default();
      let empty = summary_lines(&draft);
      assert!(
         empty
            .iter()
            .all(|(line, colors)| line.ends_with("none") && colors.is_empty())
      );
      draft.look = Look {
         colors: Some((1, 2)),
         effect: Some(5),
         ..Look::default()
      };
      draft.odd_avatar = true;
      let filled = summary_lines(&draft);
      assert_eq!(filled.len(), empty.len());
      assert_eq!(filled[0].1, vec![1, 2]);
      assert_eq!(filled[4].0, "Effect: chosen");
   }

   #[test]
   fn saving_again_replaces_the_old_code_and_removing_leaves_the_text() {
      let first = Look {
         colors: Some((1, 2)),
         ..Look::default()
      };
      let second = Look {
         colors: Some((3, 4)),
         ..Look::default()
      };
      let bio = with_code("My bio", &first);
      let changed = with_code(&bio, &second);
      assert_eq!(Look::read(&[&changed]), second);
      assert_eq!(with_code(&changed, &Look::default()), "My bio");
   }
}
