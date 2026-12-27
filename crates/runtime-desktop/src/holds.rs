use std::sync::{
   Mutex,
   PoisonError,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

#[cfg(all(target_os = "linux", x86_desktop))]
use crate::wheel;
use crate::{
   avatar_viewer,
   call_buttons,
   call_idle::{
      self,
      Timer,
   },
   composer,
   counts::{
      self,
      Count,
   },
   forward,
   image_metadata,
   reactions,
   roles,
   sidebar,
   sound_volume,
   spotify::{
      self,
      Tweak,
   },
   stream,
   super_reactions,
   user_link,
   views,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hold {
   HiddenCount(Count),
   CallIdleOff(Timer),
   AvatarViewer,
   FavoriteMedia,
   StreamQuality,
   StreamHeight(u16),
   StreamRate(u16),
   StreamKilobits(u32),
   StreamCodec(crate::stream_codec::Wanted),
   SharperStreams(crate::upscale::Upscaler),
   CollapsedChannels,
   ExpandRoles,
   StayAfterForward,
   OpenUnloadedUsers,
   SuperReactions,
   QuickReactions(u8),
   SoundVolume(u8),
   HiddenGift,
   HiddenCalls,
   HiddenRow(composer::Row),
   NoF1,
   Spotify(Tweak),
   WheelLineHeight,
   NativeTitlebar,
   NoMessageFade,
   CtrlEnterSend,
   GifPaste,
   ReplyPingOff,
   ReplyPingShift,
   ReplyPingExcept,
   ReplyPingFor(u64),
   ReplyPingRole(u64),
   QuickDeleteButton,
   VoiceUnblock,
   CoveredAvatars,
   StrippedImageMetadata,
   AnnouncedImageMetadata,
}

struct Held {
   id:   u64,
   hold: Hold,
}

impl Hold {
   const fn what(self) -> &'static str {
      match self {
         Self::HiddenCount(_) => "request counts",
         Self::CallIdleOff(_) => "call idle timers",
         Self::AvatarViewer => "avatar viewer",
         Self::FavoriteMedia => "favorite media",
         Self::StreamQuality => "stream quality",
         Self::StreamHeight(_) | Self::StreamRate(_) | Self::StreamKilobits(_) => "stream size",
         Self::StreamCodec(_) => "stream codec",
         Self::SharperStreams(_) => "sharper streams",
         Self::CollapsedChannels => "channel sidebar",
         Self::ExpandRoles => "profile roles",
         Self::StayAfterForward => "forwarding",
         Self::OpenUnloadedUsers => "user links",
         Self::SuperReactions => "super reactions",
         Self::QuickReactions(_) => "quick reactions",
         Self::SoundVolume(_) => "sound volume",
         Self::HiddenGift => "gift button",
         Self::HiddenCalls => "DM call buttons",
         Self::HiddenRow(_) => "DM list rows",
         Self::NoF1 => "F1 key",
         Self::Spotify(_) => "Spotify",
         Self::WheelLineHeight => "scroll wheel",
         Self::NativeTitlebar => "titlebar",
         Self::NoMessageFade => "message fade",
         Self::CtrlEnterSend => "message box keys",
         Self::GifPaste => "GIF picker",
         Self::ReplyPingOff
         | Self::ReplyPingShift
         | Self::ReplyPingExcept
         | Self::ReplyPingFor(_)
         | Self::ReplyPingRole(_) => "replies",
         Self::QuickDeleteButton => "message hover bar",
         Self::VoiceUnblock => "voice connection",
         Self::CoveredAvatars => "avatars",
         Self::StrippedImageMetadata | Self::AnnouncedImageMetadata => "image uploads",
      }
   }
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static MISSING: Mutex<Vec<(String, &'static str)>> = Mutex::new(Vec::new());

pub fn missing(owner: &str) -> Vec<&'static str> {
   MISSING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .filter_map(|(known, what)| (known == owner).then_some(*what))
      .collect()
}

fn note(owner: &str, hold: Hold, taken: bool) {
   let what = hold.what();
   let mut missing = MISSING.lock().unwrap_or_else(PoisonError::into_inner);
   let at = missing
      .iter()
      .position(|(known, label)| known == owner && *label == what);
   match (at, taken) {
      (Some(at), true) => {
         missing.remove(at);
      },
      (None, false) => missing.push((owner.to_owned(), what)),
      _ => {},
   }
}

pub fn take(owner: &str, hold: Hold) -> Option<u64> {
   let taken = match hold {
      Hold::CollapsedChannels => sidebar::collapse(true),
      Hold::ExpandRoles => roles::acquire(),
      Hold::StayAfterForward => forward::acquire(),
      Hold::OpenUnloadedUsers => user_link::acquire(),
      #[cfg(all(target_os = "linux", x86_desktop))]
      Hold::WheelLineHeight => wheel::acquire(),
      #[cfg(not(all(target_os = "linux", x86_desktop)))]
      Hold::WheelLineHeight => false,
      #[cfg(target_os = "linux")]
      Hold::NativeTitlebar => crate::titlebar::ready(),
      #[cfg(not(target_os = "linux"))]
      Hold::NativeTitlebar => false,
      #[cfg(x86_desktop)]
      Hold::NoMessageFade => crate::message_fade::ready(),
      #[cfg(not(x86_desktop))]
      Hold::NoMessageFade => false,
      #[cfg(any(x86_desktop, target_os = "macos"))]
      Hold::CtrlEnterSend => crate::ctrl_enter::ready(),
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      Hold::CtrlEnterSend => false,
      #[cfg(any(x86_desktop, arm64_desktop))]
      Hold::GifPaste => crate::gif_paste::ready(),
      #[cfg(not(any(x86_desktop, arm64_desktop)))]
      Hold::GifPaste => false,
      #[cfg(x86_desktop)]
      Hold::ReplyPingOff
      | Hold::ReplyPingShift
      | Hold::ReplyPingExcept
      | Hold::ReplyPingFor(_)
      | Hold::ReplyPingRole(_) => crate::reply_ping::ready(),
      #[cfg(not(x86_desktop))]
      Hold::ReplyPingOff
      | Hold::ReplyPingShift
      | Hold::ReplyPingExcept
      | Hold::ReplyPingFor(_)
      | Hold::ReplyPingRole(_) => false,
      #[cfg(all(windows, x86_desktop))]
      Hold::QuickDeleteButton => crate::hover_delete::ready(),
      #[cfg(not(all(windows, x86_desktop)))]
      Hold::QuickDeleteButton => false,
      #[cfg(windows)]
      Hold::VoiceUnblock => crate::voice_unblock::ready(),
      #[cfg(not(windows))]
      Hold::VoiceUnblock => false,
      Hold::StreamCodec(_) => crate::stream_codec::ready(),
      Hold::QuickReactions(_) => reactions::ready(),
      Hold::SoundVolume(_) => sound_volume::ready(),
      Hold::HiddenGift => composer::hide_gift(true),
      Hold::Spotify(tweak) => spotify::acquire(tweak),
      Hold::AvatarViewer => avatar_viewer::ready(),
      #[cfg(x86_desktop)]
      Hold::FavoriteMedia => crate::favorite_media::ready(),
      #[cfg(not(x86_desktop))]
      Hold::FavoriteMedia => false,
      Hold::StreamQuality => stream::ready(),
      Hold::StreamHeight(_) | Hold::StreamRate(_) | Hold::StreamKilobits(_) => stream::shapes(),
      Hold::SharperStreams(_) => crate::upscale::ready(),
      Hold::SuperReactions => super_reactions::ready(),
      Hold::HiddenCalls => call_buttons::ready(),
      Hold::HiddenRow(_) => composer::buttons::ids_hooked(),
      Hold::CoveredAvatars => views::can_cover_avatars(),
      Hold::StrippedImageMetadata | Hold::AnnouncedImageMetadata => crate::discord::hooked(),
      Hold::HiddenCount(_) | Hold::CallIdleOff(_) | Hold::NoF1 => true,
   };
   note(owner, hold, taken);
   if !taken {
      return None;
   }
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   let mut holds = HELD.lock().unwrap_or_else(PoisonError::into_inner);
   if let Hold::QuickReactions(count) = hold
      && !reactions::set(Some(count))
   {
      return None;
   }
   holds.push(Held { id, hold });
   apply(&holds);
   drop(holds);
   Some(id)
}

pub fn release(id: u64) {
   let mut holds = HELD.lock().unwrap_or_else(PoisonError::into_inner);
   let mut reactions_gone = false;
   holds.retain(|entry| {
      if entry.id != id {
         return true;
      }
      match entry.hold {
         Hold::CollapsedChannels => {
            sidebar::collapse(false);
         },
         Hold::StayAfterForward => forward::release(),
         Hold::OpenUnloadedUsers => user_link::release(),
         Hold::ExpandRoles => roles::release(),
         #[cfg(all(target_os = "linux", x86_desktop))]
         Hold::WheelLineHeight => wheel::release(),
         #[cfg(not(all(target_os = "linux", x86_desktop)))]
         Hold::WheelLineHeight => {},
         Hold::HiddenGift => {
            composer::hide_gift(false);
         },
         Hold::Spotify(tweak) => spotify::release(tweak),
         Hold::QuickReactions(_) => reactions_gone = true,
         Hold::AvatarViewer
         | Hold::FavoriteMedia
         | Hold::NoMessageFade
         | Hold::NativeTitlebar
         | Hold::CtrlEnterSend
         | Hold::GifPaste
         | Hold::ReplyPingOff
         | Hold::ReplyPingShift
         | Hold::ReplyPingExcept
         | Hold::ReplyPingFor(_)
         | Hold::ReplyPingRole(_)
         | Hold::QuickDeleteButton
         | Hold::VoiceUnblock
         | Hold::StreamQuality
         | Hold::StreamHeight(_)
         | Hold::StreamRate(_)
         | Hold::StreamKilobits(_)
         | Hold::StreamCodec(_)
         | Hold::SuperReactions
         | Hold::HiddenCalls
         | Hold::HiddenRow(_)
         | Hold::CoveredAvatars
         | Hold::StrippedImageMetadata
         | Hold::AnnouncedImageMetadata
         | Hold::NoF1
         | Hold::SoundVolume(_)
         | Hold::HiddenCount(_)
         | Hold::SharperStreams(_)
         | Hold::CallIdleOff(_) => {},
      }
      false
   });
   if reactions_gone {
      reactions::set(quick_reactions(&holds));
   }
   apply(&holds);
   drop(holds);
}

fn quick_reactions(held: &[Held]) -> Option<u8> {
   held.iter().rev().find_map(|entry| {
      if let Hold::QuickReactions(count) = entry.hold {
         Some(count)
      } else {
         None
      }
   })
}

fn newest<T>(held: &[Held], pick: impl Fn(Hold) -> Option<T>) -> Option<T> {
   held.iter().rev().find_map(|entry| pick(entry.hold))
}

fn apply(held: &[Held]) {
   counts::hide(held.iter().filter_map(|entry| {
      if let Hold::HiddenCount(count) = entry.hold {
         Some(count)
      } else {
         None
      }
   }));
   call_idle::turn_off(held.iter().filter_map(|entry| {
      if let Hold::CallIdleOff(timer) = entry.hold {
         Some(timer)
      } else {
         None
      }
   }));
   sound_volume::set(held.iter().filter_map(|entry| {
      if let Hold::SoundVolume(percent) = entry.hold {
         Some(percent)
      } else {
         None
      }
   }));
   avatar_viewer::unlock(held.iter().any(|entry| entry.hold == Hold::AvatarViewer));
   #[cfg(x86_desktop)]
   crate::favorite_media::enable(held.iter().any(|entry| entry.hold == Hold::FavoriteMedia));
   #[cfg(target_os = "linux")]
   crate::titlebar::enable(held.iter().any(|entry| entry.hold == Hold::NativeTitlebar));
   #[cfg(x86_desktop)]
   crate::message_fade::enable(held.iter().any(|entry| entry.hold == Hold::NoMessageFade));
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::ctrl_enter::enable(held.iter().any(|entry| entry.hold == Hold::CtrlEnterSend));
   #[cfg(any(x86_desktop, arm64_desktop))]
   crate::gif_paste::enable(held.iter().any(|entry| entry.hold == Hold::GifPaste));
   #[cfg(x86_desktop)]
   crate::reply_ping::set(crate::reply_ping::Rules {
      on:              held.iter().any(|entry| entry.hold == Hold::ReplyPingOff),
      shift_pings:     held.iter().any(|entry| entry.hold == Hold::ReplyPingShift),
      everyone_except: held.iter().any(|entry| entry.hold == Hold::ReplyPingExcept),
      users:           held
         .iter()
         .filter_map(|entry| {
            if let Hold::ReplyPingFor(user) = entry.hold {
               Some(user)
            } else {
               None
            }
         })
         .collect(),
      roles:           held
         .iter()
         .filter_map(|entry| {
            if let Hold::ReplyPingRole(role) = entry.hold {
               Some(role)
            } else {
               None
            }
         })
         .collect(),
   });
   #[cfg(all(windows, x86_desktop))]
   crate::hover_delete::enable(
      held
         .iter()
         .any(|entry| entry.hold == Hold::QuickDeleteButton),
   );
   #[cfg(windows)]
   crate::voice_unblock::enable(held.iter().any(|entry| entry.hold == Hold::VoiceUnblock));
   crate::stream_codec::set(newest(held, |hold| {
      if let Hold::StreamCodec(wanted) = hold {
         Some(wanted)
      } else {
         None
      }
   }));
   stream::reshape(stream::Shape {
      height:   newest(held, |hold| {
         if let Hold::StreamHeight(at) = hold {
            Some(at)
         } else {
            None
         }
      }),
      rate:     newest(held, |hold| {
         if let Hold::StreamRate(at) = hold {
            Some(at)
         } else {
            None
         }
      }),
      kilobits: newest(held, |hold| {
         if let Hold::StreamKilobits(at) = hold {
            Some(at)
         } else {
            None
         }
      }),
   });
   crate::upscale::set(newest(held, |hold| {
      if let Hold::SharperStreams(upscaler) = hold {
         Some(upscaler)
      } else {
         None
      }
   }));
   stream::unlock(held.iter().any(|entry| entry.hold == Hold::StreamQuality));
   super_reactions::enable(held.iter().any(|entry| entry.hold == Hold::SuperReactions));
   call_buttons::hide(held.iter().any(|entry| entry.hold == Hold::HiddenCalls));
   composer::hide_rows(held.iter().filter_map(|entry| {
      if let Hold::HiddenRow(row) = entry.hold {
         Some(row)
      } else {
         None
      }
   }));
   phoenix_ui_desktop::take_f1(held.iter().any(|entry| entry.hold == Hold::NoF1));
   views::cover_avatars(held.iter().any(|entry| entry.hold == Hold::CoveredAvatars));
   image_metadata::enable(
      held
         .iter()
         .any(|entry| entry.hold == Hold::StrippedImageMetadata),
   );
   image_metadata::announce(
      held
         .iter()
         .any(|entry| entry.hold == Hold::AnnouncedImageMetadata),
   );
}
