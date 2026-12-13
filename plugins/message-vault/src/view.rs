use std::{
   cell::RefCell,
   collections::HashSet,
};

use crate::{
   Kept,
   ToJson as _,
   cell_text,
   clock,
   exports::velacord::plugin::ui_handler::Event,
   images,
   kit,
   label,
   remove_entry,
   rows,
   set_tracked_servers,
   tracked_servers,
   velacord::plugin::{
      host::now,
      types::{
         Icon,
         Place,
      },
      ui::{
         Align,
         Button,
         ButtonStyle,
         Choice,
         Component,
         Dialog,
         DialogSize,
         Image,
         Mounted,
         Node,
         Space,
         Stack,
         TextStyle,
         Toggle,
         choose,
         copy,
         open_dialog,
         open_url,
         toast,
      },
   },
   wipe_all,
   with_vault,
};

const PAGE: usize = 60;
const REMOVE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 6 18 18M18 6 6 18" stroke="#000" stroke-width="2.2" stroke-linecap="round"/></svg>"##;
const RED: u32 = 0xF2_3F43;
const GOLD: u32 = 0xF0_B232;
const GREEN: u32 = 0x23_A55A;

const PAGE_ROOT: u32 = 20;
const SEARCH: u32 = 21;
const MORE: u32 = 23;
const EXPORT: u32 = 24;
const WIPE: u32 = 25;
const CLEAR_IMAGES: u32 = 26;
const CHIPS: u32 = 30;
const PICK_ROOT: u32 = 40;
const PICK_ALL: u32 = 41;
const PICK_NONE: u32 = 42;
const PICK_FILTER: u32 = 43;
const ROWS: u32 = 1000;
const FILE_SLOTS: u32 = 15;
const SLOTS: u32 = 2 + FILE_SLOTS * 2;
const PICK_ROWS: u32 = 2_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
   All,
   Direct,
   Servers,
   Here,
}

const SCOPES: [(Scope, &str); 4] = [
   (Scope::All, "All"),
   (Scope::Direct, "DMs"),
   (Scope::Servers, "Servers"),
   (Scope::Here, "This channel"),
];

struct Vault {
   _mounted:    Mounted,
   holder:      Node,
   list:        Option<Node>,
   counter:     Node,
   chips:       Vec<Node>,
   footer:      Node,
   export:      Node,
   clear:       Option<Node>,
   query:       String,
   scope:       Scope,
   here:        Option<u64>,
   limit:       usize,
   shown:       Vec<u64>,
   open_edits:  HashSet<u64>,
   open_images: HashSet<(u64, usize)>,
}

struct Server {
   id:   u64,
   name: String,
   icon: Option<String>,
}

struct Picker {
   _mounted: Mounted,
   header:   Node,
   holder:   Node,
   list:     Option<Node>,
   servers:  Vec<Server>,
   shown:    Vec<(usize, Node)>,
   query:    String,
   tracked:  HashSet<u64>,
}

thread_local! {
   static VAULT: RefCell<Option<Vault>> = const { RefCell::new(None) };
   static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

fn stack(gap: Space, align: Align, wrap: bool, vertical: bool) -> Option<Node> {
   let stack = Stack { gap, align, wrap };
   let component = if vertical {
      Component::Column(stack)
   } else {
      Component::Row(stack)
   };
   Node::create(0, &component).ok()
}

fn button_look(label: &str, style: ButtonStyle, active: bool) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active,
      disabled: false,
   })
}

fn button(tag: u32, label: &str, style: ButtonStyle) -> Option<Node> {
   Node::create(tag, &button_look(label, style, false)).ok()
}

fn image(url: &str, width: u32, height: u32) -> Option<Node> {
   Node::create(0, &Component::Image(Image {
      url: url.to_owned(),
      width,
      height,
   }))
   .ok()
}

pub(crate) fn avatar_url(user: u64, hash: Option<&str>) -> String {
   match hash {
      Some(hash) => {
         let ext = if hash.starts_with("a_") { "gif" } else { "webp" };
         format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{ext}?size=64")
      },
      None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (user >> 22) % 6),
   }
}

fn when(at: u64) -> String {
   let gone = now().saturating_sub(at);
   if gone < 60_000 {
      return "just now".to_owned();
   }
   if gone < 3_600_000 {
      return format!("{}m ago", gone / 60_000);
   }
   if gone < 86_400_000 {
      return format!("{}h ago", gone / 3_600_000);
   }
   const MONTHS: [&str; 12] = [
      "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
   ];
   let (_, month, day) = clock::civil(clock::day(at));
   format!("{day:02} {}, {}", MONTHS[month], clock::time(at))
}

fn size_text(bytes: u64) -> String {
   if bytes < 1024 {
      format!("{bytes} B")
   } else if bytes < 1024 * 1024 {
      format!("{} KB", (bytes + 512) / 1024)
   } else {
      format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
   }
}

fn is_snowflake(text: &str) -> bool {
   (16..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn fits(kept: &Kept, query: &str, scope: Scope, here: Option<u64>) -> bool {
   let in_scope = match scope {
      Scope::All => true,
      Scope::Direct => kept.guild.is_none(),
      Scope::Servers => kept.guild.is_some(),
      Scope::Here => here == Some(kept.channel),
   };
   if !in_scope {
      return false;
   }
   if query.is_empty() {
      return true;
   }
   if is_snowflake(query) {
      return kept.author.to_string() == query || kept.channel.to_string() == query;
   }
   kept.text.to_lowercase().contains(query)
      || kept.name.to_lowercase().contains(query)
      || label(kept).to_lowercase().contains(query)
}

fn slot_tag(index: u32, slot: u32) -> u32 {
   ROWS.saturating_add(index.saturating_mul(SLOTS)).saturating_add(slot)
}

fn edits_node(kept: &Kept) -> Option<Node> {
   let box_ = kit::card(None, None)?;
   let version = |label: &str, text: &str, color: Option<u32>| -> Option<Node> {
      let row = stack(Space::Sm, Align::Start, false, false)?;
      kit::add(
         &row,
         Node::create(0, &kit::line(label, TextStyle::Label, color)).ok(),
      );
      kit::add(
         &row,
         kit::text(if text.is_empty() { "(empty)" } else { text }, TextStyle::Body),
      );
      Some(row)
   };
   for (number, edit) in (1..).zip(&kept.edits) {
      kit::add(&box_, version(&format!("V{number}"), &edit.text, None));
   }
   kit::add(&box_, version("NOW", &kept.text, Some(GREEN)));
   Some(box_)
}

fn attachments_node(
   kept: &Kept,
   index: u32,
   open: &HashSet<(u64, usize)>,
   large: &mut Vec<(usize, String)>,
) -> Option<Node> {
   let row = stack(Space::Sm, Align::Start, true, false)?;
   for (at, file) in kept.files.iter().enumerate() {
      let slot = u32::try_from(at).unwrap_or(u32::MAX);
      if slot >= FILE_SLOTS {
         break;
      }
      if !images::shows_as_image(file) {
         kit::add(
            &row,
            button(
               slot_tag(index, 2 + FILE_SLOTS + slot),
               &format!("📎 {}", file.name),
               ButtonStyle::Ghost,
            ),
         );
         continue;
      }
      match images::shown_source(file) {
         Some(source) => {
            let cell = stack(Space::Xs, Align::Start, false, true)?;
            let (width, height) = images::fit(file, 240, 160);
            kit::add(&cell, image(&source, width, height));
            let opened = open.contains(&(kept.id, at));
            kit::add(
               &cell,
               button(
                  slot_tag(index, 2 + slot),
                  if opened { "Hide" } else { "View" },
                  ButtonStyle::Pill,
               ),
            );
            row.insert(&cell, None);
            if opened {
               large.push((at, source));
            }
         },
         None => {
            kit::add(
               &row,
               Node::create(
                  0,
                  &kit::line("🚫 image gone", TextStyle::Label, None),
               )
               .ok(),
            );
         },
      }
   }
   Some(row)
}

fn entry_node(kept: &Kept, index: u32, vault: &Vault) -> Option<Node> {
   let card = kit::card(None, None)?;
   let line = stack(Space::Md, Align::Start, false, false)?;
   kit::add(
      &line,
      image(&avatar_url(kept.author, kept.avatar.as_deref()), 40, 40),
   );
   let body = stack(Space::Xs, Align::Stretch, false, true)?;
   let meta = stack(Space::Sm, Align::Center, true, false)?;
   kit::add(&meta, kit::text(&kept.name, TextStyle::Heading));
   if kept.deleted {
      kit::add(&meta, kit::badge("DELETED", RED));
   } else {
      kit::add(&meta, kit::badge("EDITED", GOLD));
   }
   kit::add(&meta, kit::text(&label(kept), TextStyle::Label));
   kit::add(&meta, kit::text("·", TextStyle::Label));
   kit::add(&meta, kit::text(&when(kept.at), TextStyle::Label));
   let expanded = vault.open_edits.contains(&kept.id);
   if !kept.edits.is_empty() {
      kit::add(
         &meta,
         button(
            slot_tag(index, 0),
            &format!(
               "edited ×{} {}",
               kept.edits.len(),
               if expanded { "▴" } else { "▾" }
            ),
            ButtonStyle::Ghost,
         ),
      );
   }
   body.insert(&meta, None);
   if !kept.text.is_empty() {
      kit::add(&body, kit::text(&kept.text, TextStyle::Body));
   }
   if expanded && !kept.edits.is_empty() {
      kit::add(&body, edits_node(kept));
   }
   if !kept.stickers.is_empty() {
      kit::add(
         &body,
         kit::text(
            &format!("Sticker: {}", kept.stickers.join(", ")),
            TextStyle::Label,
         ),
      );
   }
   if !kept.files.is_empty() {
      let mut large = Vec::new();
      kit::add(
         &body,
         attachments_node(kept, index, &vault.open_images, &mut large),
      );
      for (at, source) in large {
         let Some(file) = kept.files.get(at) else {
            continue;
         };
         let (width, height) = images::fit(file, 640, 480);
         kit::add(&body, image(&source, width, height));
         let bar = stack(Space::Md, Align::Center, true, false)?;
         kit::add(&bar, kit::text(&file.name, TextStyle::Label));
         let slot = u32::try_from(at).unwrap_or(0);
         kit::add(
            &bar,
            button(
               slot_tag(index, 2 + FILE_SLOTS + slot),
               "Open original ↗",
               ButtonStyle::Ghost,
            ),
         );
         body.insert(&bar, None);
      }
   }
   let ids = stack(Space::Md, Align::Center, true, false)?;
   kit::add(
      &ids,
      kit::text(&format!("u:{}", kept.author), TextStyle::Label),
   );
   kit::add(
      &ids,
      kit::text(&format!("c:{}", kept.channel), TextStyle::Label),
   );
   body.insert(&ids, None);
   line.insert(&body, None);
   kit::add(
      &line,
      Node::create(
         slot_tag(index, 1),
         &kit::look("Remove from vault", ButtonStyle::Icon, Some(Icon::Svg(REMOVE_ICON.to_owned()))),
      )
      .ok(),
   );
   card.insert(&line, None);
   Some(card)
}

fn empty_node(text: &str) -> Option<Node> {
   let column = stack(Space::Sm, Align::Center, false, true)?;
   kit::add(&column, kit::text("🗑️", TextStyle::Heading));
   kit::add(&column, kit::text(text, TextStyle::Muted));
   Some(column)
}

fn build_list(vault: &mut Vault) -> Option<Node> {
   let list = stack(Space::Sm, Align::Stretch, false, true)?;
   let query = vault.query.trim().to_lowercase();
   let (found, total) = with_vault(|entries| {
      let found = entries
         .iter()
         .filter(|kept| fits(kept, &query, vault.scope, vault.here))
         .cloned()
         .collect::<Vec<_>>();
      (found, entries.len())
   });
   let (count, bytes) = images::info();
   let mut summary = format!("{} shown · {total} total", found.len());
   if count > 0 {
      summary.push_str(&format!(" · {count} imgs ({})", size_text(bytes)));
   }
   let _ = vault
      .counter
      .update(&kit::line(&summary, TextStyle::Muted, None));
   sync_clear(vault, count > 0);
   if found.is_empty() {
      kit::add(
         &list,
         empty_node(if total == 0 {
            "No deleted messages captured yet."
         } else {
            "Nothing matches your filters."
         }),
      );
   }
   vault.shown.clear();
   for (index, kept) in (0u32..).zip(found.iter().take(vault.limit)) {
      kit::add(&list, entry_node(kept, index, vault));
      vault.shown.push(kept.id);
   }
   if found.len() > vault.limit {
      kit::add(
         &list,
         button(
            MORE,
            &format!("Show more · {} / {}", vault.limit, found.len()),
            ButtonStyle::Secondary,
         ),
      );
   }
   Some(list)
}

fn sync_clear(vault: &mut Vault, wanted: bool) {
   match (wanted, vault.clear.is_some()) {
      (true, false) => {
         if let Some(node) = button(CLEAR_IMAGES, "Clear images", ButtonStyle::Primary) {
            vault.footer.insert(&node, Some(&vault.export));
            vault.clear = Some(node);
         }
      },
      (false, true) => {
         if let Some(node) = vault.clear.take() {
            vault.footer.remove(&node);
         }
      },
      _ => {},
   }
}

pub fn redraw() {
   VAULT.with_borrow_mut(|vault| {
      let Some(vault) = vault.as_mut() else {
         return;
      };
      let Some(list) = build_list(vault) else {
         return;
      };
      if let Some(old) = vault.list.take() {
         vault.holder.remove(&old);
      }
      vault.holder.insert(&list, None);
      vault.list = Some(list);
   });
}

fn chip(index: u32, label: &str, active: bool) -> Option<Node> {
   Node::create(CHIPS + index, &button_look(label, ButtonStyle::Pill, active)).ok()
}

pub fn open_vault(place: &Place) {
   VAULT.set(None);
   let total = with_vault(|vault| vault.len());
   let opened = (|| {
      let root = Node::create(PAGE_ROOT, &Component::Column(Stack {
         gap:   Space::Md,
         align: Align::Stretch,
         wrap:  false,
      }))
      .ok()?;
      kit::add(
         &root,
         kit::search(
            SEARCH,
            "",
            "Search text, name, or paste a user / channel ID…",
         ),
      );
      let chip_row = stack(Space::Sm, Align::Center, true, false)?;
      let mut chips = Vec::new();
      for (index, (scope, label)) in (0u32..).zip(SCOPES) {
         let node = chip(index, label, scope == Scope::All)?;
         chip_row.insert(&node, None);
         chips.push(node);
      }
      root.insert(&chip_row, None);
      let holder = kit::scroll()?;
      root.insert(&holder, None);
      let counter = kit::text("", TextStyle::Muted)?;
      root.insert(&counter, None);
      let footer = stack(Space::Sm, Align::Center, false, false)?;
      let export = button(EXPORT, "Export", ButtonStyle::Primary)?;
      footer.insert(&export, None);
      kit::add(&footer, button(WIPE, "Wipe all", ButtonStyle::Danger));
      let mounted = open_dialog(
         &Dialog {
            title:    "Message Vault".to_owned(),
            subtitle: Some(format!("{total} captured")),
            size:     DialogSize::Large,
         },
         &root,
         Some(&footer),
      )
      .ok()?;
      let mut vault = Vault {
         _mounted: mounted,
         holder,
         list: None,
         counter,
         chips,
         footer,
         export,
         clear: None,
         query: String::new(),
         scope: Scope::All,
         here: place.channel,
         limit: PAGE,
         shown: Vec::new(),
         open_edits: HashSet::new(),
         open_images: HashSet::new(),
      };
      let list = build_list(&mut vault)?;
      vault.holder.insert(&list, None);
      vault.list = Some(list);
      Some(vault)
   })();
   match opened {
      Some(vault) => {
         VAULT.set(Some(vault));
         crate::velacord::plugin::host::defer(crate::HOOK_LABELS, 0);
      },
      None => toast("Couldn't open the message vault"),
   }
}

pub async fn confirm(text: &str) -> bool {
   let picked = choose(
      None,
      Some(text.to_owned()),
      vec![
         Choice {
            label:  "OK".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   picked == Some(0)
}

fn export() {
   let messages = with_vault(|vault| vault.to_json());
   let json = format!(r#"{{"version":3,"exportedAt":{},"messages":{messages}}}"#, now());
   copy(&json);
   toast("Copied the vault as JSON");
}

fn change(work: impl FnOnce(&mut Vault)) {
   VAULT.with_borrow_mut(|vault| {
      if let Some(vault) = vault.as_mut() {
         work(vault);
      }
   });
   redraw();
}

fn set_scope(index: u32) {
   let Some(&(scope, _)) = SCOPES.get(usize::try_from(index).unwrap_or(usize::MAX)) else {
      return;
   };
   change(|vault| {
      vault.scope = scope;
      vault.limit = PAGE;
      for ((_, label), (node, (each, _))) in SCOPES.iter().zip(vault.chips.iter().zip(SCOPES)) {
         let _ = node.update(&button_look(label, ButtonStyle::Pill, each == scope));
      }
   });
}

fn row_action(tag: u32) {
   let offset = tag - ROWS;
   let slot = offset % SLOTS;
   let Some(id) = VAULT.with_borrow(|vault| {
      vault
         .as_ref()?
         .shown
         .get(usize::try_from(offset / SLOTS).ok()?)
         .copied()
   }) else {
      return;
   };
   match slot {
      0 => {
         change(|vault| {
            if !vault.open_edits.remove(&id) {
               vault.open_edits.insert(id);
            }
         });
      },
      1 => remove_entry(id),
      slot if slot < 2 + FILE_SLOTS => {
         let at = usize::try_from(slot - 2).unwrap_or(0);
         change(|vault| {
            if !vault.open_images.remove(&(id, at)) {
               vault.open_images.insert((id, at));
            }
         });
      },
      slot => {
         let at = usize::try_from(slot - 2 - FILE_SLOTS).unwrap_or(0);
         let url = with_vault(|vault| {
            vault
               .iter()
               .find(|entry| entry.id == id)
               .and_then(|entry| entry.files.get(at))
               .map(|file| file.url.clone())
         });
         if let Some(url) = url
            && open_url(&url).is_err()
         {
            toast("Couldn't open that link");
         }
      },
   }
}

fn acronym(name: &str) -> String {
   name
      .replace("'s ", " ")
      .split(|letter: char| !letter.is_alphanumeric() && letter != '_')
      .filter_map(|word| word.chars().next())
      .take(3)
      .collect()
}

fn icon_url(server: &Server) -> Option<String> {
   let hash = server.icon.as_deref()?;
   let ext = if hash.starts_with("a_") { "gif" } else { "webp" };
   Some(format!(
      "https://cdn.discordapp.com/icons/{}/{hash}.{ext}?size=32",
      server.id
   ))
}

fn picker_header(tracked: usize, total: usize) -> Component {
   kit::line(
      &format!("Tracked servers · {tracked}/{total}"),
      TextStyle::Heading,
      None,
   )
}

fn build_picker_list(picker: &mut Picker) -> Option<Node> {
   let list = stack(Space::Xs, Align::Stretch, false, true)?;
   let query = picker.query.trim().to_lowercase();
   picker.shown.clear();
   for (index, server) in picker.servers.iter().enumerate() {
      if !query.is_empty() && !server.name.to_lowercase().contains(&query) {
         continue;
      }
      let row = stack(Space::Md, Align::Center, false, false)?;
      match icon_url(server) {
         Some(url) => kit::add(&row, image(&url, 28, 28)),
         None => kit::add(&row, kit::text(&acronym(&server.name), TextStyle::Label)),
      }
      let toggle = Node::create(
         PICK_ROWS + u32::try_from(index).unwrap_or(0),
         &Component::Toggle(Toggle {
            label: server.name.clone(),
            on:    picker.tracked.contains(&server.id),
         }),
      )
      .ok()?;
      row.insert(&toggle, None);
      list.insert(&row, None);
      picker.shown.push((index, toggle));
   }
   if picker.shown.is_empty() {
      kit::add(&list, kit::text("No servers match.", TextStyle::Muted));
   }
   Some(list)
}

fn redraw_picker() {
   PICKER.with_borrow_mut(|picker| {
      let Some(picker) = picker.as_mut() else {
         return;
      };
      let _ = picker
         .header
         .update(&picker_header(picker.tracked.len(), picker.servers.len()));
      let Some(list) = build_picker_list(picker) else {
         return;
      };
      if let Some(old) = picker.list.take() {
         picker.holder.remove(&old);
      }
      picker.holder.insert(&list, None);
      picker.list = Some(list);
   });
}

async fn servers() -> Vec<Server> {
   let found = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), \
       '$.icon') FROM guilds",
      Vec::new(),
   )
   .await;
   let mut servers = found
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?.parse::<u64>().ok()?;
         let name = cell_text(row.get(1))?;
         Some(Server {
            id,
            name,
            icon: cell_text(row.get(2)),
         })
      })
      .collect::<Vec<_>>();
   servers.sort_by_key(|server| server.name.to_lowercase());
   servers
}

pub async fn open_servers() {
   PICKER.set(None);
   let servers = servers().await;
   let tracked = tracked_servers();
   let opened = (|| {
      let root = Node::create(PICK_ROOT, &Component::Column(Stack {
         gap:   Space::Md,
         align: Align::Stretch,
         wrap:  false,
      }))
      .ok()?;
      let head = stack(Space::Md, Align::Center, false, false)?;
      let header = Node::create(0, &picker_header(tracked.len(), servers.len())).ok()?;
      head.insert(&header, None);
      kit::add(&head, button(PICK_ALL, "All", ButtonStyle::Pill));
      kit::add(&head, button(PICK_NONE, "None", ButtonStyle::Pill));
      root.insert(&head, None);
      kit::add(
         &root,
         kit::text(
            "Deleted messages are only stored for the servers you switch on here. DMs are \
             handled by the toggle above.",
            TextStyle::Muted,
         ),
      );
      kit::add(&root, kit::search(PICK_FILTER, "", "Filter servers…"));
      let holder = Node::create(0, &Component::Scroll(crate::velacord::plugin::ui::Scroll {
         max_height: Some(320),
         columns:    1,
      }))
      .ok()?;
      root.insert(&holder, None);
      let mounted = open_dialog(
         &Dialog {
            title:    "Message Vault".to_owned(),
            subtitle: Some("Tracked servers".to_owned()),
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()?;
      let mut picker = Picker {
         _mounted: mounted,
         header,
         holder,
         list: None,
         servers,
         shown: Vec::new(),
         query: String::new(),
         tracked,
      };
      let list = build_picker_list(&mut picker)?;
      picker.holder.insert(&list, None);
      picker.list = Some(list);
      Some(picker)
   })();
   match opened {
      Some(picker) => PICKER.set(Some(picker)),
      None => toast("Couldn't open the server list"),
   }
}

fn set_all(on: bool) {
   let tracked = PICKER.with_borrow_mut(|picker| {
      let picker = picker.as_mut()?;
      picker.tracked = if on {
         picker.servers.iter().map(|server| server.id).collect()
      } else {
         HashSet::new()
      };
      Some(picker.tracked.clone())
   });
   if let Some(tracked) = tracked {
      set_tracked_servers(&tracked);
      redraw_picker();
   }
}

fn toggle_server(index: usize, on: bool) {
   let tracked = PICKER.with_borrow_mut(|picker| {
      let picker = picker.as_mut()?;
      let id = picker.servers.get(index)?.id;
      if on {
         picker.tracked.insert(id);
      } else {
         picker.tracked.remove(&id);
      }
      let _ = picker
         .header
         .update(&picker_header(picker.tracked.len(), picker.servers.len()));
      Some(picker.tracked.clone())
   });
   if let Some(tracked) = tracked {
      set_tracked_servers(&tracked);
   }
}

pub async fn event(tag: u32, event: Event) {
   match (tag, event) {
      (PAGE_ROOT, Event::Dismissed) => VAULT.set(None),
      (PICK_ROOT, Event::Dismissed) => PICKER.set(None),
      (SEARCH, Event::Input(text) | Event::Submit(text)) => {
         change(|vault| {
            vault.query = text;
            vault.limit = PAGE;
         });
      },
      (tag, Event::Press) if (CHIPS..CHIPS + 4).contains(&tag) => set_scope(tag - CHIPS),
      (MORE, Event::Press) => change(|vault| vault.limit += PAGE),
      (EXPORT, Event::Press) => export(),
      (WIPE, Event::Press) => {
         if confirm("Really wipe every stored deleted message?").await {
            wipe_all();
         }
      },
      (CLEAR_IMAGES, Event::Press) => {
         if confirm(
            "Clear all locally cached images? Messages stay, but images whose Discord link has \
             already expired can no longer be shown.",
         )
         .await
         {
            images::clear_images();
            redraw();
         }
      },
      (PICK_ALL, Event::Press) => set_all(true),
      (PICK_NONE, Event::Press) => set_all(false),
      (PICK_FILTER, Event::Input(text) | Event::Submit(text)) => {
         PICKER.with_borrow_mut(|picker| {
            if let Some(picker) = picker.as_mut() {
               picker.query = text;
            }
         });
         redraw_picker();
      },
      (tag, Event::Toggled(on)) if tag >= PICK_ROWS => {
         toggle_server(usize::try_from(tag - PICK_ROWS).unwrap_or(usize::MAX), on);
      },
      (tag, Event::Press) if (ROWS..PICK_ROWS).contains(&tag) => row_action(tag),
      _ => {},
   }
}
