mod cache;
mod clock;
mod lines;
mod names;
mod rights;
mod sections;
mod server;

use std::cell::RefCell;

use cache::{
   Author,
   Rules,
   author_of,
   big,
   load,
   pad,
   roles_of,
   row_value,
   rules,
   unpad,
   username,
};
use lines::Lines;
use names::{
   ADMINISTRATOR,
   GROUPS,
};
use rights::{
   Role,
   Target,
};
use sections::{
   Section,
   as_text,
   build_sections,
};
use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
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
      Scroll,
      Stack,
      Touch,
      Words,
   },
};

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Page,
   Copy,
   Section,
   Channel,
   Server,
}

const EVERYONE: &str = "@everyone";
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const RED: u32 = 0xED_4245;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

struct Page {
   _mounted: Shown,
   text:     String,
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static MENU: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
   static SECTION: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static LINES: RefCell<Lines> = RefCell::new(Lines::default());
}

const fn stack(gap: Gap, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wraps: false,
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Named("PaperLock".to_owned())),
      danger: false,
   }
}

fn is_for_people(reason: &str) -> bool {
   reason.starts_with(|first: char| first.is_ascii_uppercase()) && reason.ends_with('.')
}

fn node(component: &Part) -> Result<Node, String> {
   Node::new(u32::from(Hook::Section), component).map_err(|err| err.name().to_owned())
}

fn colored(value: &str, style: Lettering, color: Option<u32>) -> Result<Node, String> {
   Node::new(
      u32::from(Hook::Section),
      &Part::Words(Words {
         text: value.to_owned(),
         lettering: style,
         color,
      }),
   )
   .map_err(|err| err.name().to_owned())
}

fn overwrite_card(section: &Section, pill: u32) -> Result<Node, String> {
   let card = Node::new(
      u32::from(Hook::Section),
      &Part::Card(Card {
         title: None,
         edge:  None,
      }),
   )
   .or_else(|_| node(&Part::Column(stack(Gap::Small, Align::Stretch))))?;
   card.put(
      &colored(&section.title, Lettering::Title, Some(pill))?,
      None,
   );
   for line in section.text.lines() {
      let style = if line.starts_with("Allowed (") || line.starts_with("Denied (") {
         Lettering::Label
      } else {
         Lettering::Normal
      };
      card.put(&colored(line, style, None)?, None);
   }
   Ok(card)
}

fn section_card(section: &Section) -> Result<Node, String> {
   if let Some(pill) = section.pill {
      return overwrite_card(section, pill);
   }
   let title = (!section.title.is_empty()).then(|| section.title.clone());
   let card = Node::new(
      u32::from(Hook::Section),
      &Part::Card(Card {
         title: title.clone(),
         edge:  section.accent,
      }),
   )
   .or_else(|_| {
      let fallback = node(&Part::Column(stack(Gap::Small, Align::Stretch)))?;
      if let Some(title) = &title {
         fallback.put(&colored(title, Lettering::Title, None)?, None);
      }
      Ok::<Node, String>(fallback)
   })?;
   if !section.chips.is_empty() {
      let chips = node(&Part::Row(Stack {
         gap:   Gap::Tiny,
         align: Align::Middle,
         wraps: true,
      }))?;
      for role in &section.chips {
         let chip = Node::new(
            u32::from(Hook::Section),
            &Part::Badge(Badge {
               text:  role.clone(),
               color: section.accent,
            }),
         )
         .or_else(|_| colored(role, Lettering::Label, None))?;
         chips.put(&chip, None);
      }
      card.put(&chips, None);
   } else {
      for line in section.text.lines() {
         card.put(&colored(line, Lettering::Normal, None)?, None);
      }
   }
   Ok(card)
}

fn open(title: &str, sections: &[Section]) -> Result<(), String> {
   let failed = |err: Trouble| err.name().to_owned();
   let root = Node::new(
      u32::from(Hook::Page),
      &Part::Column(stack(Gap::Medium, Align::Stretch)),
   )
   .map_err(failed)?;
   let body = node(&Part::Scroll(Scroll {
      tallest: None,
      columns: 1,
   }))?;
   let list = node(&Part::Column(stack(Gap::Medium, Align::Stretch)))?;
   for section in sections {
      list.put(&section_card(section)?, None);
   }
   body.put(&list, None);
   root.put(&body, None);
   let actions = node(&Part::Row(stack(Gap::Small, Align::Middle)))?;
   let button = Node::new(
      u32::from(Hook::Copy),
      &Part::Button(Button {
         label:    "Copy".to_owned(),
         icon:     None,
         look:     ButtonLook::Second,
         active:   false,
         disabled: false,
      }),
   )
   .map_err(failed)?;
   actions.put(&button, None);
   root.put(&actions, None);
   let mounted = screen::open_page(title, &root).map_err(failed)?;
   PAGE.set(Some(Page {
      _mounted: mounted,
      text:     as_text(title, sections),
   }));
   Ok(())
}

fn open_or_say(title: &str, sections: &[Section]) {
   if let Err(err) = open(title, sections) {
      app::warn(&format!("permissions-viewer: open page failed: {err}"));
      screen::toast("Couldn't open the permissions");
   }
}

fn not_available(reason: String, otherwise: &str) -> Section {
   let friendly = is_for_people(&reason);
   if !friendly {
      app::warn(&format!("permissions-viewer: {reason}"));
   }
   Section {
      title: "Not available".to_owned(),
      text: if friendly {
         reason
      } else {
         otherwise.to_owned()
      },
      accent: Some(BLUE),
      ..Default::default()
   }
}

fn overwrite_lines(allow: u64, deny: u64) -> Vec<String> {
   let names = |mask: u64, mark: &str| {
      GROUPS
         .iter()
         .flat_map(|(_, perms)| perms.iter())
         .filter(|(bit, _)| mask & (1 << bit) != 0)
         .map(|(_, name)| format!("{mark} {name}"))
         .collect::<Vec<_>>()
   };
   let allowed = names(allow, "✅");
   let denied = names(deny & !allow, "❌");
   let mut lines = Vec::new();
   if !allowed.is_empty() {
      lines.push(format!("Allowed ({})", allowed.len()));
      lines.extend(allowed);
   }
   if !denied.is_empty() {
      lines.push(format!("Denied ({})", denied.len()));
      lines.extend(denied);
   }
   lines
}

async fn overwrite_sections(rules: &Rules) -> Vec<Section> {
   let mut role_overwrites = Vec::new();
   let mut member_overwrites = Vec::new();
   for overwrite in &rules.overwrites {
      match overwrite.target {
         Target::Role => {
            let role = rules.roles.iter().find(|role| role.id == overwrite.id);
            role_overwrites.push((role, overwrite.allow, overwrite.deny));
         },
         Target::Member => member_overwrites.push((overwrite.id, overwrite.allow, overwrite.deny)),
      }
   }
   role_overwrites.sort_by_key(|(role, ..)| std::cmp::Reverse(role.map(|role| role.position)));

   let mut sections = Vec::new();
   for (role, allow, deny) in role_overwrites {
      sections.push(overwrite_section(
         role.map_or_else(|| "Unknown Role".to_owned(), |role| role.name.clone()),
         role
            .map(|role| role.color)
            .filter(|color| *color != 0)
            .unwrap_or(VIOLET),
         allow,
         deny,
      ));
   }
   for (user_id, allow, deny) in member_overwrites {
      sections.push(overwrite_section(
         username(user_id)
            .await
            .unwrap_or_else(|| "Unknown User".to_owned()),
         BLUE,
         allow,
         deny,
      ));
   }
   sections
}

fn overwrite_section(title: String, pill: u32, allow: u64, deny: u64) -> Section {
   let lines = overwrite_lines(allow, deny);
   Section {
      title,
      text: if lines.is_empty() {
         "No permissions".to_owned()
      } else {
         lines.join("\n")
      },
      pill: Some(pill),
      ..Default::default()
   }
}

async fn show_channel(channel_id: u64) {
   let (title, sections) = match rules(channel_id).await {
      Ok(rules) => {
         let name = rules.channel.name.as_deref().unwrap_or("channel");
         let title = format!("Permissions · #{name}");
         let mut sections = overwrite_sections(&rules).await;
         if sections.is_empty() {
            sections.push(Section {
               text: "No permissions to display".to_owned(),
               accent: Some(BLUE),
               ..Default::default()
            });
         }
         (title, sections)
      },
      Err(reason) => {
         let otherwise = "Couldn't read the permissions for this channel. Try again in a moment.";
         ("Permissions".to_owned(), vec![not_available(
            reason, otherwise,
         )])
      },
   };
   open_or_say(&title, &sections);
}

async fn show_server(guild: u64) {
   let Err(reason) = server::show(guild).await else {
      return;
   };
   if is_for_people(&reason) {
      screen::toast(&reason);
      return;
   }
   app::warn(&format!("permissions-viewer: server window: {reason}"));
   screen::toast("Couldn't read the roles of this server. Try again in a moment.");
}

async fn author(message: &Message) -> Option<Author> {
   let shown = message.at("author").and_then(|author| {
      let global_name = message.text("author/global_name");
      Some(Author {
         id:          author.id("id").filter(|id| *id != 0)?,
         username:    author.text("username").unwrap_or_default(),
         global_name: global_name.unwrap_or_default(),
      })
   });
   if shown.is_some() {
      return shown;
   }
   author_of(message.id("id")?)
      .await
      .inspect_err(|err| app::warn(&format!("permissions-viewer: author of a message: {err}")))
      .ok()?
}

struct PermissionsViewer;

#[velacord_sdk::plugin(
   description: "Shows someone's roles and permissions, what a channel allows or denies, and every role of a server with its permissions and members",
   warning: "Asks Discord who has a role when you open its members. It changes nothing, and nothing is saved or sent anywhere else",
   version: "1.4.1",
   author: "Velacord",
)]
impl Plugin for PermissionsViewer {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       row("View Permissions"),
         order:      0,
         asks_first: false,
         children:   vec![],
      })?;
      ACTION.set(Some(action));
      for (hook, target, place) in [
         (Hook::Channel, On::Channel, "channel"),
         (Hook::Server, On::Guild, "server"),
      ] {
         match menus::add(u32::from(hook), target, &Row {
            face:       row("View Permissions"),
            order:      0,
            asks_first: false,
            children:   vec![],
         }) {
            Ok(menu) => MENU.with_borrow_mut(|menus| menus.push(menu)),
            Err(err) => {
               app::note(&format!(
                  "permissions-viewer: no {place} menu row: {}",
                  err.name()
               ));
            },
         }
      }
      let section = marks::add_section(u32::from(Hook::Section), "Permissions", 0)?;
      SECTION.set(Some(section));
      Ok(())
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if server::owns(tag) {
         server::event(tag, event).await;
         return;
      }
      if tag == u32::from(Hook::Copy) && matches!(event, Touch::Pressed) {
         PAGE.with_borrow(|page| {
            if let Some(page) = page {
               screen::copy(&page.text);
               screen::toast("Copied permissions");
            }
         });
      }
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let channel = screen::here().channel.or_else(|| message.channel());
      let (Some(channel), Some(author)) = (channel, author(message).await) else {
         screen::toast("Couldn't read this message. Try again in a moment.");
         return;
      };
      let (name, sections) = match load(channel, author.id, app::clock()).await {
         Ok(loaded) => {
            let sections = build_sections(loaded.channel.name.as_deref(), &loaded.permissions);
            (author.name_on(&loaded.member), sections)
         },
         Err(reason) => {
            let otherwise = "Couldn't read the permissions for this member. Try again in a moment.";
            (author.name().to_owned(), vec![not_available(
               reason, otherwise,
            )])
         },
      };
      open_or_say(&format!("Permissions · {name}"), &sections);
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      if tag == u32::from(Hook::Server) {
         show_server(id).await;
      } else {
         show_channel(id).await;
      }
   }

   fn draw(_tag: u32, user: u64) -> Option<Drawing> {
      let key = (screen::here().channel?, user);
      let (text, load) =
         LINES.with_borrow_mut(|lines| (lines.text(key), lines.wants(key, app::clock())));
      if load {
         app::later(u32::from(Hook::Section), user);
      }
      Some(Drawing {
         pieces: vec![Piece {
            text:    text?,
            color:   None,
            symbols: vec![],
         }],
         wash:   None,
      })
   }

   async fn later(_tag: u32, user: u64) {
      while let Some(channel) = LINES.with_borrow_mut(|lines| lines.next_channel(user)) {
         let line = match load(channel, user, app::clock()).await {
            Ok(loaded) => Some(loaded.permissions.summary()),
            Err(reason) => {
               if !is_for_people(&reason) {
                  app::warn(&format!("permissions-viewer: profile line: {reason}"));
               }
               None
            },
         };
         let changed =
            LINES.with_borrow_mut(|lines| lines.finish((channel, user), line, app::clock()));
         if changed {
            SECTION.with_borrow(|section| {
               if let Some(section) = section {
                  section.refresh(Some(user));
               }
            });
         }
      }
   }
}
