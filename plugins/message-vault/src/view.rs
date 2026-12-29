use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Icon,
   Spot,
   ToJson as _,
   app,
   build,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Check,
      Gap,
      Lettering,
      Node,
      Part,
      Picture,
      Scroll,
      Stack,
      Touch,
   },
};

use crate::{
   Kept,
   cell_text,
   clock,
   images,
   label,
   remove_entry,
   rows,
   set_tracked_servers,
   tracked_servers,
   tracks_dms,
   wipe_all,
   with_vault,
};

const PAGE: usize = 20;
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
const SERVERS: u32 = 27;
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
   _mounted:    Shown,
   holder:      Node,
   list:        Option<Node>,
   counter:     Node,
   saving:      Node,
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
   _mounted: Shown,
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

const THUMB_WIDTH: u32 = 240;
const THUMB_HEIGHT: u32 = 160;

fn stack(gap: Gap, align: Align, wrap: bool, vertical: bool) -> Option<Node> {
   let stack = Stack {
      gap,
      align,
      wraps: wrap,
   };
   let component = if vertical {
      Part::Column(stack)
   } else {
      Part::Row(stack)
   };
   Node::new(0, &component).ok()
}

fn button_look(label: &str, style: ButtonLook, active: bool) -> Part {
   Part::Button(Button {
      label: label.to_owned(),
      icon: None,
      look: style,
      active,
      disabled: false,
   })
}

fn button(tag: u32, label: &str, style: ButtonLook) -> Option<Node> {
   Node::new(tag, &button_look(label, style, false)).ok()
}

fn image(url: &str, width: u32, height: u32) -> Option<Node> {
   Node::new(
      0,
      &Part::Picture(Picture {
         url: url.to_owned(),
         width,
         height,
      }),
   )
   .ok()
}

pub(crate) fn avatar_url(user: u64, hash: Option<&str>) -> String {
   match hash {
      Some(hash) => {
         let ext = if hash.starts_with("a_") { "gif" } else { "png" };
         format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{ext}?size=64")
      },
      None => {
         format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (user >> 22) % 6
         )
      },
   }
}

fn when(at: u64) -> String {
   let gone = app::clock().saturating_sub(at);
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
   ROWS
      .saturating_add(index.saturating_mul(SLOTS))
      .saturating_add(slot)
}

fn edits_node(kept: &Kept) -> Option<Node> {
   let box_ = build::card(None, None)?;
   let version = |label: &str, text: &str, color: Option<u32>| -> Option<Node> {
      let row = stack(Gap::Small, Align::Start, false, false)?;
      build::add(
         &row,
         Node::new(0, &build::words(label, Lettering::Label, color)).ok(),
      );
      build::add(
         &row,
         build::text(
            if text.is_empty() { "(empty)" } else { text },
            Lettering::Normal,
         ),
      );
      Some(row)
   };
   for (number, edit) in (1..).zip(&kept.edits) {
      build::add(&box_, version(&format!("V{number}"), &edit.text, None));
   }
   build::add(&box_, version("NOW", &kept.text, Some(GREEN)));
   Some(box_)
}

fn attachments_node(
   kept: &Kept,
   index: u32,
   open: &HashSet<(u64, usize)>,
   large: &mut Vec<(usize, String)>,
) -> Option<Node> {
   let row = stack(Gap::Small, Align::Start, true, false)?;
   for (at, file) in kept.files.iter().enumerate() {
      let slot = u32::try_from(at).unwrap_or(u32::MAX);
      if slot >= FILE_SLOTS {
         break;
      }
      if !images::shows_as_image(file) {
         build::add(
            &row,
            button(
               slot_tag(index, 2 + FILE_SLOTS + slot),
               &format!("📎 {}", file.name),
               ButtonLook::Bare,
            ),
         );
         continue;
      }
      match images::shown_source(file) {
         Some(source) => {
            let (width, height) = images::fit(file, THUMB_WIDTH, THUMB_HEIGHT);
            let thumb = images::thumb_source(file, width, height).unwrap_or_else(|| source.clone());
            build::add(
               &row,
               Node::new(
                  slot_tag(index, 2 + slot),
                  &Part::Picture(Picture {
                     url: thumb,
                     width,
                     height,
                  }),
               )
               .ok(),
            );
            if open.contains(&(kept.id, at)) {
               large.push((at, source));
            }
         },
         None => {
            build::add(
               &row,
               Node::new(0, &build::words("🚫 image gone", Lettering::Label, None)).ok(),
            );
         },
      }
   }
   Some(row)
}

fn entry_node(kept: &Kept, index: u32, vault: &Vault) -> Option<Node> {
   let card = build::card(None, None)?;
   let line = stack(Gap::Medium, Align::Start, false, false)?;
   build::add(
      &line,
      image(&avatar_url(kept.author, kept.avatar.as_deref()), 36, 36),
   );
   let body = stack(Gap::Tiny, Align::Stretch, false, true)?;
   let meta = stack(Gap::Small, Align::Middle, true, false)?;
   build::add(&meta, build::text(&kept.name, Lettering::Title));
   if kept.deleted {
      build::add(&meta, build::badge("DELETED", RED));
   } else {
      build::add(&meta, build::badge("EDITED", GOLD));
   }
   build::add(&meta, build::text(&label(kept), Lettering::Label));
   build::add(&meta, build::text("·", Lettering::Label));
   build::add(&meta, build::text(&when(kept.at), Lettering::Label));
   let expanded = vault.open_edits.contains(&kept.id);
   if !kept.edits.is_empty() {
      build::add(
         &meta,
         button(
            slot_tag(index, 0),
            &format!(
               "edited ×{} {}",
               kept.edits.len(),
               if expanded { "▴" } else { "▾" }
            ),
            ButtonLook::Bare,
         ),
      );
   }
   body.put(&meta, None);
   if !kept.text.is_empty() {
      build::add(&body, build::text(&kept.text, Lettering::Normal));
   }
   if expanded && !kept.edits.is_empty() {
      build::add(&body, edits_node(kept));
   }
   if !kept.stickers.is_empty() {
      build::add(
         &body,
         build::text(
            &format!("Sticker: {}", kept.stickers.join(", ")),
            Lettering::Label,
         ),
      );
   }
   if !kept.files.is_empty() {
      let mut large = Vec::new();
      build::add(
         &body,
         attachments_node(kept, index, &vault.open_images, &mut large),
      );
      for (at, source) in large {
         let Some(file) = kept.files.get(at) else {
            continue;
         };
         let (width, height) = images::fit(file, 640, 480);
         build::add(&body, image(&source, width, height));
         let bar = stack(Gap::Medium, Align::Middle, true, false)?;
         build::add(&bar, build::text(&file.name, Lettering::Label));
         let slot = u32::try_from(at).unwrap_or(0);
         build::add(
            &bar,
            button(
               slot_tag(index, 2 + FILE_SLOTS + slot),
               "Open original ↗",
               ButtonLook::Bare,
            ),
         );
         build::add(
            &bar,
            button(slot_tag(index, 2 + slot), "Close", ButtonLook::Bare),
         );
         body.put(&bar, None);
      }
   }
   line.put(&body, None);
   build::add(
      &line,
      Node::new(
         slot_tag(index, 1),
         &build::face(
            "Remove from vault",
            ButtonLook::Symbol,
            Some(Icon::Drawn(REMOVE_ICON.to_owned())),
         ),
      )
      .ok(),
   );
   card.put(&line, None);
   Some(card)
}

fn saving_text(dms: bool, servers: usize) -> String {
   let servers = match servers {
      0 => None,
      1 => Some("1 server".to_owned()),
      count => Some(format!("{count} servers")),
   };
   match (dms, servers) {
      (true, Some(servers)) => format!("Saving from your DMs and {servers}."),
      (true, None) => "Saving from your DMs only. No server is picked yet.".to_owned(),
      (false, Some(servers)) => format!("Saving from {servers}. DMs are off."),
      (false, None) => "Nothing is saved right now. Pick a server or turn on Track DMs.".to_owned(),
   }
}

fn saving_line() -> Part {
   build::words(
      &saving_text(tracks_dms(), tracked_servers().len()),
      Lettering::Quiet,
      None,
   )
}

pub fn sync_saving() {
   VAULT.with_borrow(|vault| {
      if let Some(vault) = vault {
         let _ = vault.saving.change(&saving_line());
      }
   });
}

fn empty_node(text: &str) -> Option<Node> {
   let column = stack(Gap::Small, Align::Middle, false, true)?;
   build::add(&column, build::text("🗑️", Lettering::Title));
   build::add(&column, build::text(text, Lettering::Quiet));
   Some(column)
}

fn build_list(vault: &mut Vault) -> Option<Node> {
   let list = stack(Gap::Small, Align::Stretch, false, true)?;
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
      .change(&build::words(&summary, Lettering::Quiet, None));
   sync_clear(vault, count > 0);
   if found.is_empty() {
      build::add(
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
      build::add(&list, entry_node(kept, index, vault));
      vault.shown.push(kept.id);
   }
   if found.len() > vault.limit {
      build::add(
         &list,
         button(
            MORE,
            &format!("Show more · {} / {}", vault.limit, found.len()),
            ButtonLook::Second,
         ),
      );
   }
   Some(list)
}

fn sync_clear(vault: &mut Vault, wanted: bool) {
   match (wanted, vault.clear.is_some()) {
      (true, false) => {
         if let Some(node) = button(CLEAR_IMAGES, "Clear images", ButtonLook::Second) {
            vault.footer.put(&node, Some(&vault.export));
            vault.clear = Some(node);
         }
      },
      (false, true) => {
         if let Some(node) = vault.clear.take() {
            vault.footer.take(&node);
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
         vault.holder.take(&old);
      }
      vault.holder.put(&list, None);
      vault.list = Some(list);
   });
}

fn chip(index: u32, label: &str, active: bool) -> Option<Node> {
   Node::new(CHIPS + index, &button_look(label, ButtonLook::Pill, active)).ok()
}

pub fn open_vault(place: &Spot) {
   VAULT.set(None);
   let total = with_vault(|vault| vault.len());
   let opened = (|| {
      let root = Node::new(
         PAGE_ROOT,
         &Part::Column(Stack {
            gap:   Gap::Medium,
            align: Align::Stretch,
            wraps: false,
         }),
      )
      .ok()?;
      build::add(
         &root,
         build::search(
            SEARCH,
            "",
            "Search text, name, or paste a user / channel ID…",
         ),
      );
      let chip_row = stack(Gap::Small, Align::Middle, true, false)?;
      let mut chips = Vec::new();
      for (index, (scope, label)) in (0u32..).zip(SCOPES) {
         let node = chip(index, label, scope == Scope::All)?;
         chip_row.put(&node, None);
         chips.push(node);
      }
      root.put(&chip_row, None);
      let saving_row = stack(Gap::Small, Align::Middle, true, false)?;
      let saving = Node::new(0, &saving_line()).ok()?;
      saving_row.put(&saving, None);
      build::add(
         &saving_row,
         button(SERVERS, "Choose servers", ButtonLook::Pill),
      );
      root.put(&saving_row, None);
      let holder = build::scroll()?;
      root.put(&holder, None);
      let counter = build::text("", Lettering::Quiet)?;
      root.put(&counter, None);
      let footer = stack(Gap::Small, Align::Middle, false, false)?;
      let export = button(EXPORT, "Export", ButtonLook::Second)?;
      footer.put(&export, None);
      build::add(&footer, button(WIPE, "Wipe all", ButtonLook::Danger));
      let mounted = screen::open_dialog(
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
         saving,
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
      vault.holder.put(&list, None);
      vault.list = Some(list);
      Some(vault)
   })();
   match opened {
      Some(vault) => {
         VAULT.set(Some(vault));
         app::later(crate::HOOK_LABELS, 0);
      },
      None => screen::toast("Couldn't open the message vault"),
   }
}

pub async fn confirm(text: &str) -> bool {
   let picked = screen::ask(None, Some(text.to_owned()), screen::risky_or_cancel("OK")).await;
   picked == Some(0)
}

fn export() {
   let messages = with_vault(|vault| vault.to_json());
   let json = format!(
      r#"{{"version":3,"exportedAt":{},"messages":{messages}}}"#,
      app::clock()
   );
   screen::copy(&json);
   screen::toast("Copied the vault as JSON");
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
         let _ = node.change(&button_look(label, ButtonLook::Pill, each == scope));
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
            && screen::open_link(&url).is_err()
         {
            screen::toast("Couldn't open that link");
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
   let ext = if hash.starts_with("a_") { "gif" } else { "png" };
   Some(format!(
      "https://cdn.discordapp.com/icons/{}/{hash}.{ext}?size=32",
      server.id
   ))
}

fn picker_header(tracked: usize, total: usize) -> Part {
   build::words(
      &format!("Tracked servers · {tracked}/{total}"),
      Lettering::Title,
      None,
   )
}

fn server_toggle(server: &Server, on: bool) -> Part {
   Part::Toggle(Check {
      label: server.name.clone(),
      on,
   })
}

fn build_picker_list(picker: &mut Picker) -> Option<Node> {
   let list = stack(Gap::Tiny, Align::Stretch, false, true)?;
   let query = picker.query.trim().to_lowercase();
   picker.shown.clear();
   for (index, server) in picker.servers.iter().enumerate() {
      if !query.is_empty() && !server.name.to_lowercase().contains(&query) {
         continue;
      }
      let row = stack(Gap::Medium, Align::Middle, false, false)?;
      match icon_url(server) {
         Some(url) => build::add(&row, image(&url, 28, 28)),
         None => build::add(&row, build::text(&acronym(&server.name), Lettering::Label)),
      }
      let toggle = Node::new(
         PICK_ROWS + u32::try_from(index).unwrap_or(0),
         &server_toggle(server, picker.tracked.contains(&server.id)),
      )
      .ok()?;
      row.put(&toggle, None);
      list.put(&row, None);
      picker.shown.push((index, toggle));
   }
   if picker.shown.is_empty() {
      let empty = if picker.servers.is_empty() {
         "Your servers aren't loaded yet. Close this and open it again in a moment."
      } else {
         "No servers match."
      };
      build::add(&list, build::text(empty, Lettering::Quiet));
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
         .change(&picker_header(picker.tracked.len(), picker.servers.len()));
      let Some(list) = build_picker_list(picker) else {
         return;
      };
      if let Some(old) = picker.list.take() {
         picker.holder.take(&old);
      }
      picker.holder.put(&list, None);
      picker.list = Some(list);
   });
}

async fn servers() -> Vec<Server> {
   let found = rows(
      "SELECT k, COALESCE(json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name')), \
       COALESCE(json_extract(CAST(v AS TEXT), '$.properties.icon'), \
       json_extract(CAST(v AS TEXT), '$.icon')) FROM guilds",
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
      let root = Node::new(
         PICK_ROOT,
         &Part::Column(Stack {
            gap:   Gap::Medium,
            align: Align::Stretch,
            wraps: false,
         }),
      )
      .ok()?;
      let head = stack(Gap::Medium, Align::Middle, false, false)?;
      let header = Node::new(0, &picker_header(tracked.len(), servers.len())).ok()?;
      head.put(&header, None);
      build::add(&head, button(PICK_ALL, "All", ButtonLook::Pill));
      build::add(&head, button(PICK_NONE, "None", ButtonLook::Pill));
      root.put(&head, None);
      build::add(
         &root,
         build::text(
            "Deleted messages are only stored for the servers you switch on here. DMs have \
             their own switch in the plugin settings.",
            Lettering::Quiet,
         ),
      );
      build::add(&root, build::search(PICK_FILTER, "", "Filter servers…"));
      let holder = Node::new(
         0,
         &Part::Scroll(Scroll {
            tallest: Some(320),
            columns: 1,
         }),
      )
      .ok()?;
      root.put(&holder, None);
      let mounted = screen::open_dialog(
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
      picker.holder.put(&list, None);
      picker.list = Some(list);
      Some(picker)
   })();
   match opened {
      Some(picker) => PICKER.set(Some(picker)),
      None => screen::toast("Couldn't open the server list"),
   }
}

fn set_all(on: bool) {
   let tracked = PICKER.with_borrow_mut(|picker| {
      let picker = picker.as_mut()?;
      if picker.servers.is_empty() {
         return None;
      }
      if on {
         picker
            .tracked
            .extend(picker.servers.iter().map(|server| server.id));
      } else {
         picker.tracked.clear();
      }
      Some(picker.tracked.clone())
   });
   if let Some(tracked) = tracked {
      set_tracked_servers(&tracked);
      sync_saving();
      redraw_picker();
   }
}

fn toggle_server(index: usize, on: bool) {
   let tracked = PICKER.with_borrow_mut(|picker| {
      let picker = picker.as_mut()?;
      let server = picker.servers.get(index)?;
      if on {
         picker.tracked.insert(server.id);
      } else {
         picker.tracked.remove(&server.id);
      }
      if let Some((_, toggle)) = picker.shown.iter().find(|(shown, _)| *shown == index) {
         let _ = toggle.change(&server_toggle(server, on));
      }
      let _ = picker
         .header
         .change(&picker_header(picker.tracked.len(), picker.servers.len()));
      Some(picker.tracked.clone())
   });
   if let Some(tracked) = tracked {
      set_tracked_servers(&tracked);
      sync_saving();
   }
}

pub async fn event(tag: u32, event: Touch) {
   match (tag, event) {
      (PAGE_ROOT, Touch::Closed) => VAULT.set(None),
      (PICK_ROOT, Touch::Closed) => PICKER.set(None),
      (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
         change(|vault| {
            vault.query = text;
            vault.limit = PAGE;
         });
      },
      (tag, Touch::Pressed) if (CHIPS..CHIPS + 4).contains(&tag) => set_scope(tag - CHIPS),
      (MORE, Touch::Pressed) => change(|vault| vault.limit += PAGE),
      (SERVERS, Touch::Pressed) => open_servers().await,
      (EXPORT, Touch::Pressed) => export(),
      (WIPE, Touch::Pressed) => {
         if confirm("Really wipe every stored deleted message?").await {
            wipe_all();
         }
      },
      (CLEAR_IMAGES, Touch::Pressed) => {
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
      (PICK_ALL, Touch::Pressed) => set_all(true),
      (PICK_NONE, Touch::Pressed) => set_all(false),
      (PICK_FILTER, Touch::Typed(text) | Touch::Entered(text)) => {
         PICKER.with_borrow_mut(|picker| {
            if let Some(picker) = picker.as_mut() {
               picker.query = text;
            }
         });
         redraw_picker();
      },
      (tag, Touch::Switched(on)) if tag >= PICK_ROWS => {
         toggle_server(usize::try_from(tag - PICK_ROWS).unwrap_or(usize::MAX), on);
      },
      (tag, Touch::Pressed) if (ROWS..PICK_ROWS).contains(&tag) => row_action(tag),
      _ => {},
   }
}

#[cfg(test)]
mod tests {
   use super::saving_text;

   #[test]
   fn the_vault_says_what_it_saves() {
      assert_eq!(
         saving_text(true, 0),
         "Saving from your DMs only. No server is picked yet."
      );
      assert_eq!(saving_text(true, 1), "Saving from your DMs and 1 server.");
      assert_eq!(saving_text(false, 4), "Saving from 4 servers. DMs are off.");
   }
}
