use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::Arc,
   time::Duration,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   Shared,
   bindings::velacord::api::looks::{
      Area,
      Backdrop,
      DesignFile,
      Docked,
      Edge,
      FolderFace,
      Folders,
      Frame,
      Host,
      HostLook,
      HostWithStore,
      Lean,
      Lettering,
      LookTrouble,
      Room,
      Seat,
      ServerBar,
      Side,
      Theme,
      Tile,
   },
   calls::owner,
   files,
   media::allowed,
   next_id,
   session::aside,
   storage::wait_for_saves,
};
use crate::{
   Face,
   LookDenied,
   Platform,
   Wearer,
   permissions::Permission,
};

pub struct Look(u64);

impl Drop for Look {
   fn drop(&mut self) {
      let Some(entries_for) = crate::platform() else {
         return;
      };
      entries_for.look_dropped(self.0);
   }
}

fn platform() -> Result<&'static dyn crate::Platform, LookTrouble> {
   crate::platform().ok_or(LookTrouble::OtherSystem)
}

fn failed(why: &str) -> LookTrouble {
   LookTrouble::Failed(why.to_owned())
}

async fn away<R: Send + 'static>(
   plugin: &Arc<Shared>,
   work: impl FnOnce(&dyn Platform, &Shared) -> Result<R, LookDenied> + Send + 'static,
) -> Result<R, LookTrouble> {
   let shared = Arc::clone(plugin);
   let done = aside(plugin, move || Ok(work(platform()?, &shared)?)).await;
   done.unwrap_or_else(|| Err(failed("no thread")))
}

const MOST_PIECES: usize = 32;
const MOST_DESIGN: usize = 64 << 10;

const fn edge(edge: Edge) -> crate::Edge {
   match edge {
      Edge::Left => crate::Edge::Left,
      Edge::Right => crate::Edge::Right,
      Edge::Top => crate::Edge::Top,
      Edge::Bottom => crate::Edge::Bottom,
   }
}

const fn edge_back(edge: crate::Edge) -> Edge {
   match edge {
      crate::Edge::Left => Edge::Left,
      crate::Edge::Right => Edge::Right,
      crate::Edge::Top => Edge::Top,
      crate::Edge::Bottom => Edge::Bottom,
   }
}

const fn hold(lean: Lean) -> crate::Hold {
   match lean {
      Lean::Start => crate::Hold::Start,
      Lean::Middle => crate::Hold::Center,
      Lean::End => crate::Hold::End,
      Lean::Fill => crate::Hold::Fill,
   }
}

const fn hold_back(hold: crate::Hold) -> Lean {
   match hold {
      crate::Hold::Start => Lean::Start,
      crate::Hold::Center => Lean::Middle,
      crate::Hold::End => Lean::End,
      crate::Hold::Fill => Lean::Fill,
   }
}

const fn part(area: Area) -> crate::ScreenPart {
   match area {
      Area::Chat => crate::ScreenPart::Chat,
      Area::MessageBox => crate::ScreenPart::MessageBox,
      Area::Channels => crate::ScreenPart::Channels,
      Area::Servers => crate::ScreenPart::Servers,
      Area::Members => crate::ScreenPart::Members,
      Area::Panel => crate::ScreenPart::Panel,
      Area::TitleBar => crate::ScreenPart::TitleBar,
   }
}

const fn part_back(part: crate::ScreenPart) -> Area {
   match part {
      crate::ScreenPart::Chat => Area::Chat,
      crate::ScreenPart::MessageBox => Area::MessageBox,
      crate::ScreenPart::Channels => Area::Channels,
      crate::ScreenPart::Servers => Area::Servers,
      crate::ScreenPart::Members => Area::Members,
      crate::ScreenPart::Panel => Area::Panel,
      crate::ScreenPart::TitleBar => Area::TitleBar,
   }
}

pub(super) fn picture_file(dir: &Path, name: &str) -> Result<PathBuf, LookTrouble> {
   if files::valid_name(name) {
      Ok(dir.join(name))
   } else {
      Err(failed("that is no picture name"))
   }
}

fn picture(dir: &Path, backdrop: &Backdrop) -> Result<crate::Picture, LookTrouble> {
   Ok(crate::Picture {
      file:     picture_file(dir, &backdrop.file)?,
      strength: backdrop.strength,
      blur:     backdrop.blur,
      zoom:     backdrop.zoom,
      across:   backdrop.right,
      down:     backdrop.down,
   })
}

fn picture_back(picture: &crate::Picture) -> Option<Backdrop> {
   Some(Backdrop {
      file:     picture.file.file_name()?.to_str()?.to_owned(),
      right:    picture.across,
      down:     picture.down,
      zoom:     picture.zoom,
      blur:     picture.blur,
      strength: picture.strength,
   })
}

const fn place(seat: Seat) -> crate::ScreenPlace {
   match seat {
      Seat::Usual => crate::ScreenPlace::Usual,
      Seat::Docked(docked) => {
         crate::ScreenPlace::Docked(crate::Dock {
            edge:   edge(docked.edge),
            hold:   hold(docked.lean),
            size:   docked.thick,
            length: docked.long,
         })
      },
      Seat::Free(frame) => {
         crate::ScreenPlace::Free(crate::Spot {
            across: frame.left,
            down:   frame.top,
            wide:   frame.width,
            tall:   frame.height,
         })
      },
   }
}

const fn place_back(place: crate::ScreenPlace) -> Seat {
   match place {
      crate::ScreenPlace::Usual => Seat::Usual,
      crate::ScreenPlace::Docked(dock) => {
         Seat::Docked(Docked {
            edge:  edge_back(dock.edge),
            lean:  hold_back(dock.hold),
            thick: dock.size,
            long:  dock.length,
         })
      },
      crate::ScreenPlace::Free(spot) => {
         Seat::Free(Frame {
            left:   spot.across,
            top:    spot.down,
            width:  spot.wide,
            height: spot.tall,
         })
      },
   }
}

fn pieces(dir: &Path, tiles: Vec<Tile>) -> Result<Vec<crate::ScreenPiece>, LookTrouble> {
   if tiles.len() > MOST_PIECES {
      return Err(failed("those are too many areas"));
   }
   let pieces = tiles.into_iter().map(|tile| {
      let backdrop = tile.backdrop.as_ref();
      Ok(crate::ScreenPiece {
         part:    part(tile.area),
         place:   place(tile.seat),
         hidden:  tile.hidden,
         round:   tile.corners,
         picture: backdrop.map(|shown| picture(dir, shown)).transpose()?,
      })
   });
   pieces.collect()
}

fn tiles(pieces: Vec<crate::ScreenPiece>) -> Vec<Tile> {
   let tiles = pieces.into_iter().map(|piece| {
      Tile {
         area:     part_back(piece.part),
         seat:     place_back(piece.place),
         corners:  piece.round,
         backdrop: piece.picture.as_ref().and_then(picture_back),
         hidden:   piece.hidden,
      }
   });
   tiles.collect()
}

fn emoji_dir(files: &Path, style: &str) -> Result<PathBuf, LookTrouble> {
   if style == "apple" {
      Ok(files.join("emoji").join(style))
   } else {
      Err(LookTrouble::Failed(format!(
         "{style} is not an emoji style Velacord knows."
      )))
   }
}

impl Guest {
   pub(super) fn wear_look(&mut self, look: &crate::Look) -> Result<Resource<Look>, LookTrouble> {
      let id = next_id();
      let by = Wearer {
         plugin:  &self.plugin.name,
         returns: self.plugin.is_returning(),
      };
      platform()?.wear_look(id, by, look)?;
      self
         .table
         .push(Look(id))
         .map_err(|err| LookTrouble::Failed(err.to_string()))
   }
}

impl Host for Guest {
   fn themes(&mut self) -> Result<Vec<Theme>, LookTrouble> {
      let themes = platform()?.themes()?.into_iter().map(|theme| {
         Theme {
            name:   theme.name,
            file:   theme.file,
            author: theme.author,
            about:  theme.description,
         }
      });
      Ok(themes.collect())
   }

   fn open_themes(&mut self) -> Result<(), LookTrouble> {
      Ok(platform()?.show_theme_folder()?)
   }

   fn use_theme(&mut self, file: String) -> Result<Resource<Look>, LookTrouble> {
      self.wear_look(&crate::Look::ThemeCard(file))
   }

   fn style(&mut self, css: String) -> Result<Resource<Look>, LookTrouble> {
      self.wear_look(&crate::Look::ThemeCss(css))
   }

   fn fonts(&mut self) -> Result<Vec<String>, LookTrouble> {
      Ok(platform()?.fonts_here()?)
   }

   fn use_fonts(&mut self, text: String, code: String) -> Result<Resource<Look>, LookTrouble> {
      self.wear_look(&crate::Look::Fonts {
         main: text,
         mono: code,
      })
   }

   fn use_emoji(&mut self, style: String) -> Result<Resource<Look>, LookTrouble> {
      let dir = emoji_dir(&self.plugin.files(), &style)?;
      self.wear_look(&crate::Look::EmojiStyle(dir))
   }

   fn furnish(&mut self, room: Room) -> Result<Resource<Look>, LookTrouble> {
      let dir = self.plugin.files();
      let backdrop = room.backdrop.as_ref();
      let picture = backdrop.map(|shown| picture(&dir, shown)).transpose()?;
      self.wear_look(&crate::Look::Arrangement(crate::Arrangement {
         servers_right: room.servers == Side::Right,
         channels_right: room.channels == Side::Right,
         members_left: room.members == Side::Left,
         panel_on_top: room.panel_above,
         channels_width: room.channel_width,
         surfaces: room.surfaces.map(|surfaces| {
            crate::Surfaces {
               gap:      surfaces.gap,
               round:    surfaces.corners,
               frame:    surfaces.frame,
               servers:  surfaces.servers,
               channels: surfaces.channels,
               chat:     surfaces.chat,
               members:  surfaces.members,
               panel:    surfaces.panel,
               menus:    surfaces.menus,
               windows:  surfaces.windows,
               profile:  surfaces.profile,
               call:     surfaces.call,
            }
         }),
         picture,
      }))
   }

   fn set_server_bar(&mut self, bar: ServerBar) -> Result<Resource<Look>, LookTrouble> {
      self.wear_look(&crate::Look::ServerBar(crate::ServerBar {
         place:    edge(bar.at),
         icons:    bar.icon_size,
         spacing:  bar.gap,
         round:    bar.circles,
         centered: bar.middle,
         search:   bar.search,
      }))
   }

   fn set_folders(&mut self, folders: Folders) -> Result<Resource<Look>, LookTrouble> {
      self.wear_look(&crate::Look::Folders(crate::FolderRules {
         second_bar:            folders.own_bar,
         animate:               folders.moves,
         keep_icons:            folders.icons_stay,
         icon:                  match folders.face {
            FolderFace::Never => crate::FolderIcon::Never,
            FolderFace::Always => crate::FolderIcon::Always,
            FolderFace::WhenSeveral => crate::FolderIcon::SeveralOpen,
         },
         close_on_other_server: folders.closes_elsewhere,
         close_on_home:         folders.closes_on_home,
         close_after_pick:      folders.closes_on_pick,
         one_at_a_time:         folders.only_one,
         open_with_server:      folders.opens_with_server,
      }))
   }

   fn lay_out(&mut self, tiles: Vec<Tile>) -> Result<Resource<Look>, LookTrouble> {
      let pieces = pieces(&self.plugin.files(), tiles)?;
      self.wear_look(&crate::Look::Layout(pieces))
   }

   fn camera_picture(&mut self, file: String) -> Result<Resource<Look>, LookTrouble> {
      let file = picture_file(&self.plugin.files(), &file)?;
      self.wear_look(&crate::Look::CameraPicture(file))
   }

   fn restart(&mut self) -> Result<(), LookTrouble> {
      wait_for_saves(Duration::from_secs(2));
      Ok(platform()?.restart()?)
   }
}

impl HostLook for Guest {
   fn drop(&mut self, look: Resource<Look>) -> wasmtime::Result<()> {
      self.release(look)
   }
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn letter(accessor: &Accessor<T, Self>, lettering: Lettering) -> Result<(), LookTrouble> {
      let face = match lettering {
         Lettering::Usual => Face::Discord,
         Lettering::System => Face::System,
         Lettering::Imported => Face::LoadTheme,
      };
      away(&owner(accessor), move |platform, plugin| {
         platform.set_face(&plugin.name, face)
      })
      .await
   }

   async fn import_font(accessor: &Accessor<T, Self>) -> Result<bool, LookTrouble> {
      away(&owner(accessor), |platform, plugin| {
         platform.import_font(&plugin.name)
      })
      .await
   }

   async fn fetch_font(accessor: &Accessor<T, Self>, link: String) -> Result<String, LookTrouble> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Http) {
         return Err(failed("Adding fonts from a link needs the web permission."));
      }
      away(&plugin, move |platform, plugin| {
         platform.add_font(&plugin.files().join("fonts"), &link)
      })
      .await
   }

   async fn fetch_emoji(accessor: &Accessor<T, Self>, style: String) -> Result<u32, LookTrouble> {
      let plugin = owner(accessor);
      let dir = emoji_dir(&plugin.files(), &style)?;
      away(&plugin, move |platform, _| platform.get_emoji_style(&dir)).await
   }

   async fn edit_tiles(
      accessor: &Accessor<T, Self>,
      given: Vec<Tile>,
   ) -> Result<Option<Vec<Tile>>, LookTrouble> {
      let plugin = owner(accessor);
      let pieces = pieces(&plugin.files(), given)?;
      let edited = away(&plugin, move |platform, _| platform.edit_layout(&pieces)).await?;
      Ok(edited.map(tiles))
   }

   async fn pick_picture(accessor: &Accessor<T, Self>) -> Result<Option<String>, LookTrouble> {
      away(&owner(accessor), |platform, plugin| {
         platform.pick_picture(&plugin.files())
      })
      .await
   }

   async fn save_design(
      accessor: &Accessor<T, Self>,
      name: String,
      design: String,
      pictures: Vec<String>,
   ) -> Result<bool, LookTrouble> {
      if design.len() > MOST_DESIGN || pictures.len() > MOST_PIECES {
         return Err(failed("that design is too big"));
      }
      if !pictures.iter().all(|name| files::valid_name(name)) {
         return Err(failed("that is no picture name"));
      }
      away(&owner(accessor), move |platform, plugin| {
         platform.export_design(&plugin.files(), &name, &design, &pictures)
      })
      .await
   }

   async fn open_design(accessor: &Accessor<T, Self>) -> Result<Option<DesignFile>, LookTrouble> {
      let found = away(&owner(accessor), |platform, plugin| {
         platform.import_design(&plugin.files())
      })
      .await?;
      Ok(found.map(|found| {
         DesignFile {
            design:   found.design,
            pictures: found.pictures,
         }
      }))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_layout_comes_back_the_way_it_was_given() {
      let backdrop = Backdrop {
         file:     "sky.png".to_owned(),
         right:    1.0,
         down:     2.0,
         zoom:     3.0,
         blur:     4.0,
         strength: 5.0,
      };
      let tile = |area, seat, backdrop| {
         Tile {
            area,
            seat,
            corners: Some(6.0),
            backdrop,
            hidden: true,
         }
      };
      let docked = Seat::Docked(Docked {
         edge:  Edge::Left,
         lean:  Lean::End,
         thick: 7.0,
         long:  8.0,
      });
      let free = Seat::Free(Frame {
         left:   9.0,
         top:    10.0,
         width:  11.0,
         height: 12.0,
      });
      let given = || {
         vec![
            tile(Area::MessageBox, docked, Some(backdrop.clone())),
            tile(Area::Members, free, None),
            tile(Area::TitleBar, Seat::Usual, None),
         ]
      };
      let back = tiles(pieces(Path::new("pictures"), given()).unwrap());
      assert_eq!(format!("{back:?}"), format!("{:?}", given()));
   }

   #[test]
   fn pictures_stay_in_their_folder() {
      let dir = Path::new("pictures");
      assert_eq!(picture_file(dir, "sky.png").unwrap(), dir.join("sky.png"));
      assert!(picture_file(dir, "../sky.png").is_err());
      assert!(emoji_dir(dir, "apple").is_ok() && emoji_dir(dir, "..").is_err());
   }
}
