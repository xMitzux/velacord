mod menu;

use std::cell::RefCell;

use velacord::plugin::{
   appearance::{
      FolderIcon,
      FolderRules,
      Look,
      LookError,
      set_folders,
   },
   log::{
      Level,
      write,
   },
   ui::{
      Choice,
      MenuTarget,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Bar,
   Closing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, velacord_sdk::Choice)]
enum ShowIcon {
   #[choice(value = "never", label = "Never")]
   Never,
   #[choice(value = "always", label = "Always")]
   Always,
   #[choice(value = "several", label = "When more than one folder is open")]
   Several,
}

#[expect(clippy::struct_excessive_bools, reason = "every setting is its own switch")]
#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "secondBar",
      title = "Second server bar",
      description = "Shows the servers of your open folders in their own bar next to the server list. Stays away while Theme Studio changes the place, size or spacing of the server list",
      default = true
   )]
   second_bar:            bool,
   #[setting(
      key = "animate",
      title = "Slide the second bar",
      description = "The bar slides in and out instead of just appearing",
      default = true
   )]
   animate:               bool,
   #[setting(
      key = "folderIcon",
      title = "Folder icon in the second bar",
      description = "Shows the folder's own icon above its servers",
      default = ShowIcon::Always
   )]
   icon:                  ShowIcon,
   #[setting(
      key = "keepIcons",
      title = "Keep the small server icons",
      description = "An open folder in the server list still shows the small icons of its servers. Only counts while the second bar is on",
      default = true
   )]
   keep_icons:            bool,
   #[setting(
      key = "closeOnOtherServer",
      title = "Close all folders outside of folders",
      description = "Closes every folder when you open a server that is in no folder, or your direct messages",
      default = false
   )]
   close_on_other_server: bool,
   #[setting(
      key = "closeOnHome",
      title = "Close all folders with the Home button",
      description = "Closes every folder when you click the Discord button at the top of the server list",
      default = false
   )]
   close_on_home:         bool,
   #[setting(
      key = "oneAtATime",
      title = "Only one open folder",
      description = "Opening a folder closes the other ones",
      default = false
   )]
   one_at_a_time:         bool,
   #[setting(
      key = "closeAfterPick",
      title = "Close a folder after you pick a server",
      description = "Closes the folder when you open one of its servers",
      default = false
   )]
   close_after_pick:      bool,
   #[setting(
      key = "openWithServer",
      title = "Open the folder of a server",
      description = "Opens the folder when you go to a server in it, for example with Ctrl+K",
      default = false
   )]
   open_with_server:      bool,
}

thread_local! {
   static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
}

const fn rules(options: &Options) -> FolderRules {
   FolderRules {
      second_bar:            options.second_bar,
      animate:               options.animate,
      keep_icons:            options.keep_icons,
      icon:                  match options.icon {
         ShowIcon::Never => FolderIcon::Never,
         ShowIcon::Always => FolderIcon::Always,
         ShowIcon::Several => FolderIcon::SeveralOpen,
      },
      close_on_other_server: options.close_on_other_server,
      close_on_home:         options.close_on_home,
      close_after_pick:      options.close_after_pick,
      one_at_a_time:         options.one_at_a_time,
      open_with_server:      options.open_with_server,
   }
}

fn follow(options: &Options) -> Result<(), String> {
   match set_folders(rules(options)) {
      Ok(look) => {
         LOOK.set(Some(look));
         Ok(())
      },
      Err(LookError::NotOnThisPlatform) => Err("This Discord version is not supported yet".to_owned()),
      Err(LookError::Failed(why)) => Err(why),
   }
}

struct BetterFolders;

#[velacord_sdk::plugin(
   platform: "windows",
   min_velacord: "2026.12.22.0400",
   grants: [],
   settings: Options,
   tags: Hook,
   description: "Shows the servers of your open folders in a second bar next to the server list, and can open and close folders for you",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BetterFolders {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      follow(&options)?;
      menu::show(&options);
      Ok(())
   }

   fn menu_children(tag: Hook, _target: MenuTarget, _id: u64) -> Vec<Choice> {
      menu::children(tag, &Options::load())
   }

   async fn menu_action(tag: Hook, child: Option<u32>, _target: MenuTarget, _id: u64) {
      menu::pressed(tag, child);
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if let Err(why) = follow(&options) {
         write(Level::Warn, &format!("better-folders: {why}"));
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   pub(crate) fn usual() -> Options {
      Options {
         second_bar:            true,
         animate:               true,
         icon:                  ShowIcon::Always,
         keep_icons:            false,
         close_on_other_server: false,
         close_on_home:         false,
         one_at_a_time:         false,
         close_after_pick:      false,
         open_with_server:      false,
      }
   }

   #[test]
   fn every_setting_reaches_its_own_rule() {
      let usual = usual();
      let sent = rules(&usual);
      assert!(sent.second_bar && sent.animate);
      assert!(!sent.keep_icons && !sent.close_on_other_server && !sent.close_on_home);
      assert!(!sent.one_at_a_time && !sent.close_after_pick && !sent.open_with_server);
      assert!(matches!(sent.icon, FolderIcon::Always));
      assert!(rules(&Options { keep_icons: true, ..usual.clone() }).keep_icons);
      assert!(rules(&Options { close_on_other_server: true, ..usual.clone() }).close_on_other_server);
      assert!(rules(&Options { close_on_home: true, ..usual.clone() }).close_on_home);
      assert!(rules(&Options { one_at_a_time: true, ..usual.clone() }).one_at_a_time);
      assert!(rules(&Options { close_after_pick: true, ..usual.clone() }).close_after_pick);
      assert!(rules(&Options { open_with_server: true, ..usual.clone() }).open_with_server);
      assert!(matches!(rules(&Options { icon: ShowIcon::Never, ..usual.clone() }).icon, FolderIcon::Never));
      assert!(matches!(rules(&Options { icon: ShowIcon::Several, ..usual }).icon, FolderIcon::SeveralOpen));
   }
}
