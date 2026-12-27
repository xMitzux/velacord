use std::{
   path::Path,
   time::Duration,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use crate::{
   Face,
   LookError,
   permissions::Permission,
   wasm::{
      Guest,
      bindings::velacord::plugin::appearance::{
         self,
         Theme,
      },
      calls::owner,
      next_id,
      session::off_thread,
      storage::wait_for_saves,
   },
};

pub struct Look(u64);

impl Drop for Look {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.drop_look(self.0);
      }
   }
}

impl From<LookError> for appearance::LookError {
   fn from(err: LookError) -> Self {
      match err {
         LookError::NotOnThisPlatform => Self::NotOnThisPlatform,
         LookError::Failed(why) => Self::Failed(why),
      }
   }
}

fn platform() -> Result<&'static dyn crate::Platform, appearance::LookError> {
   crate::platform().ok_or(appearance::LookError::NotOnThisPlatform)
}

const MOST_PIECES: usize = 32;
const MOST_DESIGN: usize = 64 << 10;

const fn edge(edge: appearance::Edge) -> crate::Edge {
   match edge {
      appearance::Edge::Left => crate::Edge::Left,
      appearance::Edge::Right => crate::Edge::Right,
      appearance::Edge::Top => crate::Edge::Top,
      appearance::Edge::Bottom => crate::Edge::Bottom,
   }
}

const fn edge_back(edge: crate::Edge) -> appearance::Edge {
   match edge {
      crate::Edge::Left => appearance::Edge::Left,
      crate::Edge::Right => appearance::Edge::Right,
      crate::Edge::Top => appearance::Edge::Top,
      crate::Edge::Bottom => appearance::Edge::Bottom,
   }
}

fn picture(
   dir: &Path,
   picture: appearance::Picture,
) -> Result<crate::Picture, appearance::LookError> {
   if !super::files::valid_name(&picture.file) {
      return Err(appearance::LookError::Failed(
         "that is no picture name".to_owned(),
      ));
   }
   Ok(crate::Picture {
      file:     dir.join(picture.file),
      strength: picture.strength,
      blur:     picture.blur,
      zoom:     picture.zoom,
      across:   picture.across,
      down:     picture.down,
   })
}

fn picture_back(picture: &crate::Picture) -> Option<appearance::Picture> {
   Some(appearance::Picture {
      file:     picture.file.file_name()?.to_str()?.to_owned(),
      strength: picture.strength,
      blur:     picture.blur,
      zoom:     picture.zoom,
      across:   picture.across,
      down:     picture.down,
   })
}

fn pieces(
   dir: &Path,
   pieces: Vec<appearance::Piece>,
) -> Result<Vec<crate::ScreenPiece>, appearance::LookError> {
   if pieces.len() > MOST_PIECES {
      return Err(appearance::LookError::Failed(
         "those are too many areas".to_owned(),
      ));
   }
   pieces
      .into_iter()
      .map(|piece| {
         Ok(crate::ScreenPiece {
            part:    match piece.part {
               appearance::Part::Servers => crate::ScreenPart::Servers,
               appearance::Part::Channels => crate::ScreenPart::Channels,
               appearance::Part::Chat => crate::ScreenPart::Chat,
               appearance::Part::Members => crate::ScreenPart::Members,
               appearance::Part::Panel => crate::ScreenPart::Panel,
               appearance::Part::TitleBar => crate::ScreenPart::TitleBar,
               appearance::Part::MessageBox => crate::ScreenPart::MessageBox,
            },
            place:   match piece.place {
               appearance::Place::Usual => crate::ScreenPlace::Usual,
               appearance::Place::Docked(dock) => {
                  crate::ScreenPlace::Docked(crate::Dock {
                     edge:   edge(dock.edge),
                     hold:   match dock.hold {
                        appearance::Hold::Fill => crate::Hold::Fill,
                        appearance::Hold::Start => crate::Hold::Start,
                        appearance::Hold::Center => crate::Hold::Center,
                        appearance::Hold::End => crate::Hold::End,
                     },
                     size:   dock.size,
                     length: dock.length,
                  })
               },
               appearance::Place::Free(spot) => {
                  crate::ScreenPlace::Free(crate::Spot {
                     across: spot.across,
                     down:   spot.down,
                     wide:   spot.wide,
                     tall:   spot.tall,
                  })
               },
            },
            hidden:  piece.hidden,
            round:   piece.round,
            picture: piece.picture.map(|shown| picture(dir, shown)).transpose()?,
         })
      })
      .collect()
}

fn pieces_back(pieces: Vec<crate::ScreenPiece>) -> Vec<appearance::Piece> {
   pieces
      .into_iter()
      .map(|piece| {
         appearance::Piece {
            part:    match piece.part {
               crate::ScreenPart::Servers => appearance::Part::Servers,
               crate::ScreenPart::Channels => appearance::Part::Channels,
               crate::ScreenPart::Chat => appearance::Part::Chat,
               crate::ScreenPart::Members => appearance::Part::Members,
               crate::ScreenPart::Panel => appearance::Part::Panel,
               crate::ScreenPart::TitleBar => appearance::Part::TitleBar,
               crate::ScreenPart::MessageBox => appearance::Part::MessageBox,
            },
            place:   match piece.place {
               crate::ScreenPlace::Usual => appearance::Place::Usual,
               crate::ScreenPlace::Docked(dock) => {
                  appearance::Place::Docked(appearance::Dock {
                     edge:   edge_back(dock.edge),
                     hold:   match dock.hold {
                        crate::Hold::Fill => appearance::Hold::Fill,
                        crate::Hold::Start => appearance::Hold::Start,
                        crate::Hold::Center => appearance::Hold::Center,
                        crate::Hold::End => appearance::Hold::End,
                     },
                     size:   dock.size,
                     length: dock.length,
                  })
               },
               crate::ScreenPlace::Free(spot) => {
                  appearance::Place::Free(appearance::Spot {
                     across: spot.across,
                     down:   spot.down,
                     wide:   spot.wide,
                     tall:   spot.tall,
                  })
               },
            },
            hidden:  piece.hidden,
            round:   piece.round,
            picture: piece.picture.as_ref().and_then(picture_back),
         }
      })
      .collect()
}

impl Guest {
   fn look(&mut self, look: &crate::Look) -> Result<Resource<Look>, appearance::LookError> {
      let id = next_id();
      platform()?.set_look(id, look)?;
      self
         .table
         .push(Look(id))
         .map_err(|err| appearance::LookError::Failed(err.to_string()))
   }
}

impl appearance::Host for Guest {
   fn themes(&mut self) -> Result<Vec<Theme>, appearance::LookError> {
      Ok(platform()?
         .themes()?
         .into_iter()
         .map(|theme| {
            Theme {
               file:        theme.file,
               name:        theme.name,
               description: theme.description,
               author:      theme.author,
            }
         })
         .collect())
   }

   fn apply_theme(&mut self, file: String) -> Result<Resource<Look>, appearance::LookError> {
      self.look(&crate::Look::ThemeFile(file))
   }

   fn theme_css(&mut self, css: String) -> Result<Resource<Look>, appearance::LookError> {
      self.look(&crate::Look::ThemeCss(css))
   }

   fn open_themes_folder(&mut self) -> Result<(), appearance::LookError> {
      Ok(platform()?.open_themes_folder()?)
   }

   fn fonts(&mut self) -> Result<Vec<String>, appearance::LookError> {
      Ok(platform()?.font_families()?)
   }

   fn set_fonts(
      &mut self,
      main: String,
      mono: String,
   ) -> Result<Resource<Look>, appearance::LookError> {
      self.look(&crate::Look::Fonts { main, mono })
   }

   fn set_emoji_style(&mut self, style: String) -> Result<Resource<Look>, appearance::LookError> {
      let dir = emoji_dir(&super::files::dir_for(&self.plugin.storage), &style)?;
      self.look(&crate::Look::EmojiStyle(dir))
   }

   fn arrange(
      &mut self,
      arrangement: appearance::Arrangement,
   ) -> Result<Resource<Look>, appearance::LookError> {
      use appearance::Side;
      let dir = super::files::dir_for(&self.plugin.storage);
      let picture = arrangement
         .picture
         .map(|shown| picture(&dir, shown))
         .transpose()?;
      self.look(&crate::Look::Arrangement(crate::Arrangement {
         servers_right: arrangement.servers == Side::Right,
         channels_right: arrangement.channels == Side::Right,
         members_left: arrangement.members == Side::Left,
         panel_on_top: arrangement.panel_on_top,
         channels_width: arrangement.channels_width,
         surfaces: arrangement.surfaces.map(|surfaces| {
            crate::Surfaces {
               gap:      surfaces.gap,
               round:    surfaces.round,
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

   fn set_server_bar(
      &mut self,
      bar: appearance::ServerBar,
   ) -> Result<Resource<Look>, appearance::LookError> {
      self.look(&crate::Look::ServerBar(crate::ServerBar {
         place:    edge(bar.place),
         icons:    bar.icons,
         spacing:  bar.spacing,
         round:    bar.round,
         centered: bar.centered,
         search:   bar.search,
      }))
   }

   fn set_folders(
      &mut self,
      rules: appearance::FolderRules,
   ) -> Result<Resource<Look>, appearance::LookError> {
      use appearance::FolderIcon;
      self.look(&crate::Look::Folders(crate::FolderRules {
         second_bar:            rules.second_bar,
         animate:               rules.animate,
         keep_icons:            rules.keep_icons,
         icon:                  match rules.icon {
            FolderIcon::Never => crate::FolderIcon::Never,
            FolderIcon::Always => crate::FolderIcon::Always,
            FolderIcon::SeveralOpen => crate::FolderIcon::SeveralOpen,
         },
         close_on_other_server: rules.close_on_other_server,
         close_on_home:         rules.close_on_home,
         close_after_pick:      rules.close_after_pick,
         one_at_a_time:         rules.one_at_a_time,
         open_with_server:      rules.open_with_server,
      }))
   }

   fn set_camera_picture(&mut self, file: String) -> Result<Resource<Look>, appearance::LookError> {
      if !super::files::valid_name(&file) {
         return Err(appearance::LookError::Failed(
            "that is no picture name".to_owned(),
         ));
      }
      let file = super::files::dir_for(&self.plugin.storage).join(file);
      self.look(&crate::Look::CameraPicture(file))
   }

   fn set_layout(
      &mut self,
      list: Vec<appearance::Piece>,
   ) -> Result<Resource<Look>, appearance::LookError> {
      let dir = super::files::dir_for(&self.plugin.storage);
      let list = pieces(&dir, list)?;
      self.look(&crate::Look::Layout(list))
   }

   fn restart(&mut self) -> Result<(), appearance::LookError> {
      wait_for_saves(Duration::from_secs(2));
      Ok(platform()?.restart()?)
   }
}

impl appearance::HostLook for Guest {
   fn drop(&mut self, look: Resource<Look>) -> wasmtime::Result<()> {
      self.table.delete(look)?;
      Ok(())
   }
}

impl<T: Send> appearance::HostWithStore<T> for HasSelf<Guest> {
   async fn edit_layout(
      accessor: &Accessor<T, Self>,
      list: Vec<appearance::Piece>,
   ) -> Result<Option<Vec<appearance::Piece>>, appearance::LookError> {
      let plugin = owner(accessor);
      let list = pieces(&super::files::dir_for(&plugin.storage), list)?;
      off_thread(&plugin, move || {
         Ok(platform()?.edit_layout(&list)?.map(pieces_back))
      })
      .await
      .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn export_design(
      accessor: &Accessor<T, Self>,
      name: String,
      design: String,
      pictures: Vec<String>,
   ) -> Result<bool, appearance::LookError> {
      if design.len() > MOST_DESIGN || pictures.len() > MOST_PIECES {
         return Err(appearance::LookError::Failed(
            "that design is too big".to_owned(),
         ));
      }
      if !pictures.iter().all(|name| super::files::valid_name(name)) {
         return Err(appearance::LookError::Failed(
            "that is no picture name".to_owned(),
         ));
      }
      let plugin = owner(accessor);
      let dir = super::files::dir_for(&plugin.storage);
      off_thread(&plugin, move || {
         Ok(platform()?.export_design(&dir, &name, &design, &pictures)?)
      })
      .await
      .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn import_design(
      accessor: &Accessor<T, Self>,
   ) -> Result<Option<appearance::ImportedDesign>, appearance::LookError> {
      let plugin = owner(accessor);
      let dir = super::files::dir_for(&plugin.storage);
      off_thread(&plugin, move || {
         Ok(platform()?.import_design(&dir)?.map(|found| {
            appearance::ImportedDesign {
               design:   found.design,
               pictures: found.pictures,
            }
         }))
      })
      .await
      .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn pick_picture(
      accessor: &Accessor<T, Self>,
   ) -> Result<Option<String>, appearance::LookError> {
      let plugin = owner(accessor);
      let dir = super::files::dir_for(&plugin.storage);
      off_thread(&plugin, move || Ok(platform()?.pick_picture(&dir)?))
         .await
         .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn import_font(accessor: &Accessor<T, Self>) -> Result<bool, appearance::LookError> {
      let plugin = owner(accessor);
      let name = plugin.name.clone();
      off_thread(&plugin, move || Ok(platform()?.import_font(&name)?))
         .await
         .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn add_font(
      accessor: &Accessor<T, Self>,
      link: String,
   ) -> Result<String, appearance::LookError> {
      let plugin = owner(accessor);
      if !super::media::allowed(&plugin, Permission::Http) {
         return Err(appearance::LookError::Failed(
            "Adding fonts from a link needs the web permission.".to_owned(),
         ));
      }
      let dir = super::files::dir_for(&plugin.storage).join("fonts");
      off_thread(&plugin, move || Ok(platform()?.add_font(&dir, &link)?))
         .await
         .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn get_emoji_style(
      accessor: &Accessor<T, Self>,
      style: String,
   ) -> Result<u32, appearance::LookError> {
      let plugin = owner(accessor);
      let dir = emoji_dir(&super::files::dir_for(&plugin.storage), &style)?;
      off_thread(&plugin, move || Ok(platform()?.get_emoji_style(&dir)?))
         .await
         .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }

   async fn set_face(
      accessor: &Accessor<T, Self>,
      face: appearance::Face,
   ) -> Result<(), appearance::LookError> {
      let plugin = owner(accessor);
      let name = plugin.name.clone();
      let face = match face {
         appearance::Face::Discord => Face::Discord,
         appearance::Face::System => Face::System,
         appearance::Face::Imported => Face::Imported,
      };
      off_thread(&plugin, move || Ok(platform()?.set_face(&name, face)?))
         .await
         .ok_or_else(|| appearance::LookError::Failed("no thread".to_owned()))?
   }
}

fn emoji_dir(
   files: &std::path::Path,
   style: &str,
) -> Result<std::path::PathBuf, appearance::LookError> {
   match style {
      "apple" => Ok(files.join("emoji").join(style)),
      _ => {
         Err(appearance::LookError::Failed(format!(
            "{style} is not an emoji style Velacord knows."
         )))
      },
   }
}
