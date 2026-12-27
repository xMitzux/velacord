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
use exports::velacord::plugin::ui_handler::Event;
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
use velacord::plugin::{
   entities::Message,
   host::{
      defer,
      now,
   },
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Decorator,
      MessageAction,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Piece,
      Rendered,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      add_menu_action,
      add_message_action,
      add_profile_section,
      copy,
      current_place,
      open_page,
      toast,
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
   _mounted: Mounted,
   text:     String,
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<velacord::plugin::ui::Action>> = const { RefCell::new(None) };
   static MENU: RefCell<Vec<velacord::plugin::ui::Action>> = const { RefCell::new(Vec::new()) };
   static SECTION: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static LINES: RefCell<Lines> = RefCell::new(Lines::default());
}

const fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Mana("PaperLock".to_owned())),
      danger: false,
   }
}

fn is_for_people(reason: &str) -> bool {
   reason.starts_with(|first: char| first.is_ascii_uppercase()) && reason.ends_with('.')
}

fn node(component: &Component) -> Result<Node, String> {
   Node::create(u32::from(Hook::Section), component).map_err(|err| err.name().to_owned())
}

fn colored(value: &str, style: TextStyle, color: Option<u32>) -> Result<Node, String> {
   Node::create(
      u32::from(Hook::Section),
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color,
      }),
   )
   .map_err(|err| err.name().to_owned())
}

fn overwrite_card(section: &Section, pill: u32) -> Result<Node, String> {
   let card = Node::create_card(u32::from(Hook::Section), &Card {
      title:  None,
      accent: None,
   })
   .or_else(|_| node(&Component::Column(stack(Space::Sm, Align::Stretch))))?;
   card.insert(&colored(&section.title, TextStyle::Heading, Some(pill))?, None);
   for line in section.text.lines() {
      let style = if line.starts_with("Allowed (") || line.starts_with("Denied (") {
         TextStyle::Label
      } else {
         TextStyle::Body
      };
      card.insert(&colored(line, style, None)?, None);
   }
   Ok(card)
}

fn section_card(section: &Section) -> Result<Node, String> {
   if let Some(pill) = section.pill {
      return overwrite_card(section, pill);
   }
   let title = (!section.title.is_empty()).then(|| section.title.clone());
   let card = Node::create_card(u32::from(Hook::Section), &Card {
      title:  title.clone(),
      accent: section.accent,
   })
   .or_else(|_| {
      let fallback = node(&Component::Column(stack(Space::Sm, Align::Stretch)))?;
      if let Some(title) = &title {
         fallback.insert(&colored(title, TextStyle::Heading, None)?, None);
      }
      Ok::<Node, String>(fallback)
   })?;
   if !section.chips.is_empty() {
      let chips = node(&Component::Row(Stack {
         gap:   Space::Xs,
         align: Align::Center,
         wrap:  true,
      }))?;
      for role in &section.chips {
         let chip = Node::create_badge(u32::from(Hook::Section), &Badge {
            text:  role.clone(),
            color: section.accent,
         })
         .or_else(|_| colored(role, TextStyle::Label, None))?;
         chips.insert(&chip, None);
      }
      card.insert(&chips, None);
   } else {
      for line in section.text.lines() {
         card.insert(&colored(line, TextStyle::Body, None)?, None);
      }
   }
   Ok(card)
}

fn open(title: &str, sections: &[Section]) -> Result<(), String> {
   let failed = |err: velacord::plugin::ui::UiError| err.name().to_owned();
   let root = Node::create(
      u32::from(Hook::Page),
      &Component::Column(stack(Space::Md, Align::Stretch)),
   )
   .map_err(failed)?;
   let body = node(&Component::Scroll(Scroll {
      max_height: None,
      columns:    1,
   }))?;
   let list = node(&Component::Column(stack(Space::Md, Align::Stretch)))?;
   for section in sections {
      list.insert(&section_card(section)?, None);
   }
   body.insert(&list, None);
   root.insert(&body, None);
   let actions = node(&Component::Row(stack(Space::Sm, Align::Center)))?;
   let button = Node::create(
      u32::from(Hook::Copy),
      &Component::Button(Button {
         label:    "Copy".to_owned(),
         icon:     None,
         style:    ButtonStyle::Secondary,
         active:   false,
         disabled: false,
      }),
   )
   .map_err(failed)?;
   actions.insert(&button, None);
   root.insert(&actions, None);
   let mounted = open_page(title, &root).map_err(failed)?;
   PAGE.set(Some(Page {
      _mounted: mounted,
      text:     as_text(title, sections),
   }));
   Ok(())
}

fn open_or_say(title: &str, sections: &[Section]) {
   if let Err(err) = open(title, sections) {
      write(
         Level::Warn,
         &format!("permissions-viewer: open page failed: {err}"),
      );
      toast("Couldn't open the permissions");
   }
}

fn not_available(reason: String, otherwise: &str) -> Section {
   let friendly = is_for_people(&reason);
   if !friendly {
      write(Level::Warn, &format!("permissions-viewer: {reason}"));
   }
   Section {
      title: "Not available".to_owned(),
      text: if friendly { reason } else { otherwise.to_owned() },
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
         role.map(|role| role.color).filter(|color| *color != 0).unwrap_or(VIOLET),
         allow,
         deny,
      ));
   }
   for (user_id, allow, deny) in member_overwrites {
      sections.push(overwrite_section(
         username(user_id).await.unwrap_or_else(|| "Unknown User".to_owned()),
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
         ("Permissions".to_owned(), vec![not_available(reason, otherwise)])
      },
   };
   open_or_say(&title, &sections);
}

async fn show_server(guild: u64) {
   let Err(reason) = server::show(guild).await else {
      return;
   };
   if is_for_people(&reason) {
      toast(&reason);
      return;
   }
   write(Level::Warn, &format!("permissions-viewer: server window: {reason}"));
   toast("Couldn't read the roles of this server. Try again in a moment.");
}

async fn author(message: &Message) -> Option<Author> {
   let shown = message.author().and_then(|author| {
      let global_name = message
         .json()
         .get("author")
         .and_then(|author| author.get("global_name")?.text());
      Some(Author {
         id:          author.id().filter(|id| *id != 0)?,
         username:    author.username().unwrap_or_default(),
         global_name: global_name.unwrap_or_default(),
      })
   });
   if shown.is_some() {
      return shown;
   }
   author_of(message.id()?)
      .await
      .inspect_err(|err| write(Level::Warn, &format!("permissions-viewer: author of a message: {err}")))
      .ok()?
}

struct PermissionsViewer;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Shows someone's roles and permissions, what a channel allows or denies, and every role of a server with its permissions and members",
   warning: "Asks Discord who has a role when you open its members. It changes nothing, and nothing is saved or sent anywhere else",
   min_velacord: "2026.12.25.2341",
   version: "1.4.1",
   author: "Velacord",
)]
impl Plugin for PermissionsViewer {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         row("View Permissions"),
         priority:    0,
         conditional: false,
         children:    vec![],
      })?;
      ACTION.set(Some(action));
      for (hook, target, place) in [
         (Hook::Channel, MenuTarget::Channel, "channel"),
         (Hook::Server, MenuTarget::Guild, "server"),
      ] {
         match add_menu_action(u32::from(hook), target, &MenuAction {
            row:         row("View Permissions"),
            priority:    0,
            conditional: false,
            children:    vec![],
         }) {
            Ok(menu) => MENU.with_borrow_mut(|menus| menus.push(menu)),
            Err(err) => {
               write(
                  Level::Info,
                  &format!("permissions-viewer: no {place} menu row: {}", err.name()),
               );
            },
         }
      }
      let section = add_profile_section(u32::from(Hook::Section), "Permissions", 0)?;
      SECTION.set(Some(section));
      Ok(())
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if server::owns(tag) {
         server::event(tag, event).await;
         return;
      }
      if tag == u32::from(Hook::Copy) && matches!(event, Event::Press) {
         PAGE.with_borrow(|page| {
            if let Some(page) = page {
               copy(&page.text);
               toast("Copied permissions");
            }
         });
      }
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let channel = current_place().channel.or_else(|| message.channel());
      let (Some(channel), Some(author)) = (channel, author(message).await) else {
         toast("Couldn't read this message. Try again in a moment.");
         return;
      };
      let (name, sections) = match load(channel, author.id, now()).await {
         Ok(loaded) => {
            let sections = build_sections(loaded.channel.name.as_deref(), &loaded.permissions);
            (author.name_on(&loaded.member), sections)
         },
         Err(reason) => {
            let otherwise = "Couldn't read the permissions for this member. Try again in a moment.";
            (author.name().to_owned(), vec![not_available(reason, otherwise)])
         },
      };
      open_or_say(&format!("Permissions · {name}"), &sections);
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if tag == u32::from(Hook::Server) {
         show_server(id).await;
      } else {
         show_channel(id).await;
      }
   }

   fn render(_tag: u32, user: u64) -> Option<Rendered> {
      let key = (current_place().channel?, user);
      let (text, load) = LINES.with_borrow_mut(|lines| (lines.text(key), lines.wants(key, now())));
      if load {
         defer(u32::from(Hook::Section), user);
      }
      Some(Rendered {
         pieces: vec![Piece {
            text:  text?,
            color: None,
            icons: vec![],
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, user: u64) {
      while let Some(channel) = LINES.with_borrow_mut(|lines| lines.next_channel(user)) {
         let line = match load(channel, user, now()).await {
            Ok(loaded) => Some(loaded.permissions.summary()),
            Err(reason) => {
               if !is_for_people(&reason) {
                  write(Level::Warn, &format!("permissions-viewer: profile line: {reason}"));
               }
               None
            },
         };
         let changed = LINES.with_borrow_mut(|lines| lines.finish((channel, user), line, now()));
         if changed {
            SECTION.with_borrow(|section| {
               if let Some(section) = section {
                  section.invalidate(Some(user));
               }
            });
         }
      }
   }
}
