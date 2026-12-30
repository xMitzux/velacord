use std::{
   collections::BTreeSet,
   sync::Mutex,
};

use crate::{
   call_bar,
   call_idle::{
      self,
      Timer,
   },
   composer::{
      self,
      buttons,
   },
   counts::{
      self,
      Count,
   },
   discord,
   image_metadata,
   picture_viewer,
   reactions,
   sidebar,
   sound_level,
   stream,
   stream_codec::{
      self,
      Wanted,
   },
   super_reactions,
   switches::{
      ALL_ROLES,
      CodeSwitch,
      KEEP_PLACE,
      Music,
      NO_GIFT_BUTTON,
      UNLOADED_USERS,
      locked,
   },
   upscale::{
      self,
      Upscaler,
   },
   views,
};

macro_rules! only {
   ($here:meta => $ready:expr) => {{
      #[cfg($here)]
      let ready = $ready;
      #[cfg(not($here))]
      let ready = false;
      ready
   }};
}

macro_rules! of {
   ($kind:ident) => {
      |hold| {
         if let Hold::$kind(value) = hold {
            Some(value)
         } else {
            None
         }
      }
   };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hold {
   AnnouncedImageMetadata,
   PictureViewer,
   CallIdleOff(Timer),
   CollapsedChannels,
   CoveredAvatars,
   CtrlEnterSend,
   ExpandRoles,
   FavoriteMedia,
   GifPaste,
   HiddenCalls,
   HiddenCount(Count),
   HiddenGift,
   HiddenRow(composer::Row),
   NativeTitlebar,
   NoF1,
   NoMessageFade,
   OpenUnloadedUsers,
   QuickDeleteButton,
   QuickReactions(u8),
   ReplyPingExcept,
   ReplyPingFor(u64),
   ReplyPingOff,
   ReplyPingRole(u64),
   ReplyPingShift,
   SharperStreams(Upscaler),
   SoundVolume(u8),
   Spotify(Music),
   StayAfterForward,
   StreamCodec(Wanted),
   StreamHeight(u16),
   StreamKilobits(u32),
   StreamQuality,
   StreamRate(u16),
   StrippedImageMetadata,
   SuperReactions,
   VoiceUnblock,
   WheelLineHeight,
}

impl Hold {
   const fn place(self) -> &'static str {
      match self {
         Self::AnnouncedImageMetadata | Self::StrippedImageMetadata => "image uploads",
         Self::PictureViewer => "avatar viewer",
         Self::CallIdleOff(_) => "hanging up when idle",
         Self::CollapsedChannels => "channel sidebar",
         Self::CoveredAvatars => "avatars",
         Self::CtrlEnterSend => "keys in the message box",
         Self::ExpandRoles => "profile roles",
         Self::FavoriteMedia => "favorite media",
         Self::GifPaste => "GIF picker",
         Self::HiddenCalls => "call buttons in DMs",
         Self::HiddenCount(_) => "request counts",
         Self::HiddenGift => "gift button",
         Self::HiddenRow(_) => "rows of the DM list",
         Self::NativeTitlebar => "titlebar",
         Self::NoF1 => "F1 key",
         Self::NoMessageFade => "message fade",
         Self::OpenUnloadedUsers => "user links",
         Self::QuickDeleteButton => "bar on hovered messages",
         Self::QuickReactions(_) => "quick reactions",
         Self::ReplyPingExcept
         | Self::ReplyPingFor(_)
         | Self::ReplyPingOff
         | Self::ReplyPingRole(_)
         | Self::ReplyPingShift => "replies",
         Self::SharperStreams(_) => "sharper streams",
         Self::SoundVolume(_) => "sound volume",
         Self::Spotify(_) => "Spotify",
         Self::StayAfterForward => "forwarding",
         Self::StreamCodec(_) => "stream codec",
         Self::StreamHeight(_) | Self::StreamKilobits(_) | Self::StreamRate(_) => "stream size",
         Self::StreamQuality => "stream quality",
         Self::SuperReactions => "super reactions",
         Self::VoiceUnblock => "voice connection",
         Self::WheelLineHeight => "scroll wheel",
      }
   }

   const fn code(self) -> Option<&'static CodeSwitch> {
      match self {
         Self::ExpandRoles => Some(&ALL_ROLES),
         Self::HiddenGift => Some(&NO_GIFT_BUTTON),
         Self::OpenUnloadedUsers => Some(&UNLOADED_USERS),
         Self::Spotify(music) => Some(music.switch()),
         Self::StayAfterForward => Some(&KEEP_PLACE),
         _ => None,
      }
   }

   fn start(self) -> bool {
      if let Some(code) = self.code() {
         return code.join();
      }
      match self {
         Self::CollapsedChannels => sidebar::collapse(true),
         Self::WheelLineHeight => {
            only!(all(target_os = "linux", x86_desktop) => crate::wheel::acquire())
         },
         _ => self.can_work(),
      }
   }

   fn stop(self) {
      if let Some(code) = self.code() {
         return code.leave();
      }
      match self {
         Self::CollapsedChannels => {
            sidebar::collapse(false);
         },
         #[cfg(all(target_os = "linux", x86_desktop))]
         Self::WheelLineHeight => crate::wheel::release(),
         _ => {},
      }
   }

   fn can_work(self) -> bool {
      match self {
         Self::AnnouncedImageMetadata | Self::StrippedImageMetadata => discord::hooked(),
         Self::PictureViewer => picture_viewer::ready(),
         Self::CoveredAvatars => views::can_cover_avatars(),
         Self::CtrlEnterSend => {
            only!(any(x86_desktop, target_os = "macos") => crate::enter_to_send::ready())
         },
         Self::FavoriteMedia => only!(x86_desktop => crate::favorite_media::ready()),
         Self::GifPaste => only!(any(x86_desktop, arm64_desktop) => crate::gif_paste::ready()),
         Self::HiddenCalls => call_bar::ready(),
         Self::HiddenRow(_) => buttons::watches_ids(),
         Self::NativeTitlebar => only!(target_os = "linux" => crate::titlebar::ready()),
         Self::NoMessageFade => only!(x86_desktop => crate::fade_times::ready()),
         Self::QuickDeleteButton => {
            only!(all(windows, x86_desktop) => crate::hover_delete::ready())
         },
         Self::QuickReactions(_) => reactions::ready(),
         Self::ReplyPingExcept
         | Self::ReplyPingFor(_)
         | Self::ReplyPingOff
         | Self::ReplyPingRole(_)
         | Self::ReplyPingShift => only!(x86_desktop => crate::reply_mention::ready()),
         Self::SharperStreams(_) => upscale::ready(),
         Self::SoundVolume(_) => sound_level::ready(),
         Self::StreamCodec(_) => stream_codec::ready(),
         Self::StreamHeight(_) | Self::StreamKilobits(_) | Self::StreamRate(_) => stream::shapes(),
         Self::StreamQuality => stream::ready(),
         Self::SuperReactions => super_reactions::ready(),
         Self::VoiceUnblock => only!(windows => crate::voice_unblock::ready()),
         Self::CallIdleOff(_)
         | Self::CollapsedChannels
         | Self::ExpandRoles
         | Self::HiddenCount(_)
         | Self::HiddenGift
         | Self::NoF1
         | Self::OpenUnloadedUsers
         | Self::Spotify(_)
         | Self::StayAfterForward
         | Self::WheelLineHeight => true,
      }
   }
}

struct Holds {
   last: u64,
   held: Vec<(u64, Hold)>,
}

impl Holds {
   const fn none() -> Self {
      Self {
         last: 0,
         held: Vec::new(),
      }
   }

   fn add(&mut self, hold: Hold) -> u64 {
      self.last += 1;
      self.held.push((self.last, hold));
      self.last
   }

   fn remove(&mut self, id: u64) -> Option<Hold> {
      let at = self.held.iter().position(|&(known, _)| known == id)?;
      Some(self.held.remove(at).1)
   }

   fn has(&self, hold: Hold) -> bool {
      self.held.iter().any(|&(_, held)| held == hold)
   }

   fn all<T>(&self, pick: impl Fn(Hold) -> Option<T>) -> impl DoubleEndedIterator<Item = T> {
      self.held.iter().filter_map(move |&(_, held)| pick(held))
   }

   fn newest<T>(&self, pick: impl Fn(Hold) -> Option<T>) -> Option<T> {
      self.all(pick).next_back()
   }

   fn apply(&self) {
      picture_viewer::unlock(self.has(Hold::PictureViewer));
      call_bar::hide(self.has(Hold::HiddenCalls));
      call_idle::switch_away(self.all(of!(CallIdleOff)));
      composer::drop_rows(self.all(of!(HiddenRow)));
      counts::hide(self.all(of!(HiddenCount)));
      image_metadata::announce(self.has(Hold::AnnouncedImageMetadata));
      image_metadata::enable(self.has(Hold::StrippedImageMetadata));
      phoenix_ui_desktop::claim_f1(self.has(Hold::NoF1));
      sound_level::set(self.all(of!(SoundVolume)));
      stream::reshape(stream::Shape {
         height:   self.newest(of!(StreamHeight)),
         rate:     self.newest(of!(StreamRate)),
         kilobits: self.newest(of!(StreamKilobits)),
      });
      stream::unlock(self.has(Hold::StreamQuality));
      stream_codec::set(self.newest(of!(StreamCodec)));
      super_reactions::enable(self.has(Hold::SuperReactions));
      upscale::set(self.newest(of!(SharperStreams)));
      views::cover_avatars(self.has(Hold::CoveredAvatars));
      self.apply_here();
   }

   fn apply_here(&self) {
      #[cfg(x86_desktop)]
      {
         crate::favorite_media::enable(self.has(Hold::FavoriteMedia));
         crate::fade_times::enable(self.has(Hold::NoMessageFade));
         crate::reply_mention::set(crate::reply_mention::Rules {
            on:              self.has(Hold::ReplyPingOff),
            shift_pings:     self.has(Hold::ReplyPingShift),
            everyone_except: self.has(Hold::ReplyPingExcept),
            users:           self.all(of!(ReplyPingFor)).collect(),
            roles:           self.all(of!(ReplyPingRole)).collect(),
         });
      }
      #[cfg(any(x86_desktop, target_os = "macos"))]
      crate::enter_to_send::enable(self.has(Hold::CtrlEnterSend));
      #[cfg(any(x86_desktop, arm64_desktop))]
      crate::gif_paste::enable(self.has(Hold::GifPaste));
      #[cfg(all(windows, x86_desktop))]
      crate::hover_delete::enable(self.has(Hold::QuickDeleteButton));
      #[cfg(target_os = "linux")]
      crate::titlebar::enable(self.has(Hold::NativeTitlebar));
      #[cfg(windows)]
      crate::voice_unblock::enable(self.has(Hold::VoiceUnblock));
   }
}

type Missing = BTreeSet<(String, &'static str)>;

static HOLDS: Mutex<Holds> = Mutex::new(Holds::none());
static MISSING: Mutex<Missing> = Mutex::new(Missing::new());

pub fn missing(plugin: &str) -> Vec<&'static str> {
   let missing = locked(&MISSING);
   missing
      .iter()
      .filter(|(owner, _)| owner == plugin)
      .map(|&(_, place)| place)
      .collect()
}

pub fn take(plugin: &str, hold: Hold) -> Option<u64> {
   let started = hold.start();
   let entry = (plugin.to_owned(), hold.place());
   if !started {
      locked(&MISSING).insert(entry);
      return None;
   }
   locked(&MISSING).remove(&entry);
   let mut holds = locked(&HOLDS);
   if let Hold::QuickReactions(count) = hold
      && !reactions::set(Some(count))
   {
      return None;
   }
   let id = holds.add(hold);
   holds.apply();
   Some(id)
}

pub fn release(id: u64) {
   let mut holds = locked(&HOLDS);
   let Some(hold) = holds.remove(id) else {
      return;
   };
   hold.stop();
   if matches!(hold, Hold::QuickReactions(_)) {
      reactions::set(holds.newest(of!(QuickReactions)));
   }
   holds.apply();
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_newest_wish_counts_until_it_is_gone() {
      let mut holds = Holds::none();
      let first = holds.add(Hold::StreamHeight(720));
      let second = holds.add(Hold::StreamHeight(1080));
      holds.add(Hold::StreamRate(60));
      assert_ne!(first, second);
      assert_eq!(holds.newest(of!(StreamHeight)), Some(1080));
      assert!(holds.remove(second) == Some(Hold::StreamHeight(1080)));
      assert!(holds.remove(second).is_none());
      assert_eq!(holds.newest(of!(StreamHeight)), Some(720));
      assert_eq!(holds.newest(of!(StreamKilobits)), None);
   }

   #[test]
   fn every_wish_of_a_kind_is_listed_in_order() {
      let mut holds = Holds::none();
      for user in [3, 1, 2] {
         holds.add(Hold::ReplyPingFor(user));
      }
      holds.add(Hold::ReplyPingRole(9));
      assert_eq!(holds.all(of!(ReplyPingFor)).collect::<Vec<_>>(), [3, 1, 2]);
      assert!(holds.has(Hold::ReplyPingRole(9)));
      assert!(!holds.has(Hold::ReplyPingRole(8)));
   }
}
