mod menu;

use velacord_sdk::{
   app,
   looks::{
      self,
      FolderFace,
      Folders,
      Look,
      LookTrouble,
   },
   menus::{
      Choice,
      On,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Bar,
   Closing,
}

velacord_sdk::options! {
   second_bar = switch(on),
      "Second server bar",
      "Shows the servers of your open folders in their own bar next to the server list. Stays away while Theme Studio changes the place, size or spacing of the server list";

   animate = switch(on),
      "Slide the second bar",
      "The bar slides in and out instead of just appearing";

   icon as "folderIcon" = one_of ShowIcon {
      Never "Never",
      *Always "Always",
      Several "When more than one folder is open",
   },
      "Folder icon in the second bar",
      "Shows the folder's own icon above its servers";

   keep_icons = switch(on),
      "Keep the small server icons",
      "An open folder in the server list still shows the small icons of its servers. Only counts while the second bar is on";

   close_on_other_server = switch(off),
      "Close all folders outside of folders",
      "Closes every folder when you open a server that is in no folder, or your direct messages";

   close_on_home = switch(off),
      "Close all folders with the Home button",
      "Closes every folder when you click the Discord button at the top of the server list";

   one_at_a_time = switch(off),
      "Only one open folder",
      "Only one folder stays open at a time";

   close_after_pick = switch(off),
      "Close a folder after you pick a server",
      "Closes the folder when you open one of its servers";

   open_with_server = switch(off),
      "Open the folder of a server",
      "Opens the folder when you go to a server in it, for example with Ctrl+K";
}

velacord_sdk::memory! {
   LOOK: Option<Look>;
}

const fn rules(options: &Options) -> Folders {
   Folders {
      own_bar:           options.second_bar,
      moves:             options.animate,
      icons_stay:        options.keep_icons,
      face:              match options.icon {
         ShowIcon::Never => FolderFace::Never,
         ShowIcon::Always => FolderFace::Always,
         ShowIcon::Several => FolderFace::WhenSeveral,
      },
      closes_elsewhere:  options.close_on_other_server,
      closes_on_home:    options.close_on_home,
      closes_on_pick:    options.close_after_pick,
      only_one:          options.one_at_a_time,
      opens_with_server: options.open_with_server,
   }
}

fn follow(options: &Options) -> Result<(), String> {
   match looks::set_folders(rules(options)) {
      Ok(look) => {
         LOOK.set(Some(look));
         Ok(())
      },
      Err(LookTrouble::OtherSystem) => Err("This Discord version is not supported yet".to_owned()),
      Err(LookTrouble::Failed(why)) => Err(why),
   }
}

struct BetterFolders;

#[velacord_sdk::plugin(
   platform: "windows",
   options: Options,
   tags: Hook,
   description: "Shows the servers of your open folders in a second bar next to the server list, and can open and close folders for you",
   warning: "Saves only its settings on this PC and sends nothing itself. Discord remembers which folders are open, as it does when you click them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BetterFolders {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      follow(&options)?;
      menu::show(&options);
      Ok(())
   }

   fn row_children(tag: Hook, _target: On, _id: u64) -> Vec<Choice> {
      menu::children(tag, &Options::load())
   }

   async fn row_chosen(tag: Hook, child: Option<u32>, _target: On, _id: u64) {
      menu::pressed(tag, child);
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(why) = follow(&options) {
         app::warn(&format!("better-folders: {why}"));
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
      assert!(sent.own_bar && sent.moves);
      assert!(!sent.icons_stay && !sent.closes_elsewhere && !sent.closes_on_home);
      assert!(!sent.only_one && !sent.closes_on_pick && !sent.opens_with_server);
      assert!(matches!(sent.face, FolderFace::Always));
      assert!(
         rules(&Options {
            keep_icons: true,
            ..usual.clone()
         })
         .icons_stay
      );
      assert!(
         rules(&Options {
            close_on_other_server: true,
            ..usual.clone()
         })
         .closes_elsewhere
      );
      assert!(
         rules(&Options {
            close_on_home: true,
            ..usual.clone()
         })
         .closes_on_home
      );
      assert!(
         rules(&Options {
            one_at_a_time: true,
            ..usual.clone()
         })
         .only_one
      );
      assert!(
         rules(&Options {
            close_after_pick: true,
            ..usual.clone()
         })
         .closes_on_pick
      );
      assert!(
         rules(&Options {
            open_with_server: true,
            ..usual.clone()
         })
         .opens_with_server
      );
      assert!(matches!(
         rules(&Options {
            icon: ShowIcon::Never,
            ..usual.clone()
         })
         .face,
         FolderFace::Never
      ));
      assert!(matches!(
         rules(&Options {
            icon: ShowIcon::Several,
            ..usual
         })
         .face,
         FolderFace::WhenSeveral
      ));
   }
}
