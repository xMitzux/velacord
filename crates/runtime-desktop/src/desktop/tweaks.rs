use std::ops::RangeInclusive;

use phoenix_runtime::{
   Denied,
   Tweak,
};

use crate::{
   call_idle::Timer,
   composer::Row,
   counts::Count,
   holds::Hold,
   reactions,
   stream_codec::Wanted,
   switches::Music,
   upscale::Upscaler,
};

const LINUX: bool = cfg!(target_os = "linux");
const MACOS: bool = cfg!(target_os = "macos");
const WINDOWS: bool = cfg!(windows);
const X86: bool = cfg!(x86_desktop);

pub fn hold_for(tweak: Tweak) -> Result<Hold, Denied> {
   let hold = match tweak {
      Tweak::CollapseChannels => Hold::CollapsedChannels,
      Tweak::ExpandProfileRoles => Hold::ExpandRoles,
      Tweak::FavoriteMedia => Hold::FavoriteMedia,
      Tweak::GifPaste => Hold::GifPaste,
      Tweak::HideFriendRequestCount => Hold::HiddenCount(Count::FriendRequests),
      Tweak::HideMessageRequestCount => Hold::HiddenCount(Count::MessageRequests),
      Tweak::KeepDmCalls => Hold::CallIdleOff(Timer::DmCall),
      Tweak::NoAfkMove => Hold::CallIdleOff(Timer::ServerAfk),
      Tweak::NoF1 => Hold::NoF1,
      Tweak::OpenUnloadedUsers => Hold::OpenUnloadedUsers,
      Tweak::SaveAvatars => Hold::PictureViewer,
      Tweak::SharperStreams => Hold::SharperStreams(Upscaler::AnyCard),
      Tweak::SpotifyKeepActivityWhenIdle => Hold::Spotify(Music::WhileIdle),
      Tweak::SpotifyKeepPlayingInVoice => Hold::Spotify(Music::InCalls),
      Tweak::StayAfterForward => Hold::StayAfterForward,
      Tweak::StreamCodec(first, second) => Hold::StreamCodec(Wanted { first, second }),
      Tweak::SuperReactions => Hold::SuperReactions,
      Tweak::UnlockStreamQuality => Hold::StreamQuality,

      Tweak::CtrlEnterSend => only_on(X86 || MACOS, Hold::CtrlEnterSend)?,
      Tweak::NativeTitlebar => only_on(LINUX, Hold::NativeTitlebar)?,
      Tweak::NoAnimationMessageFade => only_on(X86, Hold::NoMessageFade)?,
      Tweak::QuickDeleteButton => only_on(WINDOWS && X86, Hold::QuickDeleteButton)?,
      Tweak::ReplyPingExcept => only_on(X86, Hold::ReplyPingExcept)?,
      Tweak::ReplyPingFor(user) => only_on(X86, Hold::ReplyPingFor(user))?,
      Tweak::ReplyPingOff => only_on(X86, Hold::ReplyPingOff)?,
      Tweak::ReplyPingRole(role) => only_on(X86, Hold::ReplyPingRole(role))?,
      Tweak::ReplyPingShift => only_on(X86, Hold::ReplyPingShift)?,
      Tweak::SharperStreamsNvidia => only_on(WINDOWS, Hold::SharperStreams(Upscaler::Nvidia))?,
      Tweak::VoiceUnblock => only_on(WINDOWS, Hold::VoiceUnblock)?,
      Tweak::WheelLineHeight => only_on(LINUX && X86, Hold::WheelLineHeight)?,
      Tweak::NoHaptics => return Err(Denied::NotOnThisPlatform),

      Tweak::QuickReactions(count) => within(1..=reactions::MOST, count, Hold::QuickReactions)?,
      Tweak::SoundVolume(percent) => within(0..=100, percent, Hold::SoundVolume)?,
      Tweak::StreamHeight(pixels) => within(144..=2160, pixels, Hold::StreamHeight)?,
      Tweak::StreamKilobits(rate) => within(500..=50_000, rate, Hold::StreamKilobits)?,
      Tweak::StreamRate(frames) => within(5..=144, frames, Hold::StreamRate)?,
   };
   Ok(hold)
}

const HIDDEN: [(&str, Hold); 5] = [
   ("avatars", Hold::CoveredAvatars),
   ("composer.gift", Hold::HiddenGift),
   ("dm.call", Hold::HiddenCalls),
   ("image-metadata", Hold::StrippedImageMetadata),
   ("image-metadata.toasts", Hold::AnnouncedImageMetadata),
];

pub fn hidden(id: &str) -> Result<Hold, Denied> {
   let row = || Row::named(id).map(Hold::HiddenRow);
   let known = HIDDEN.iter().find(|(name, _)| *name == id);
   let hold = known.map(|(_, hold)| *hold).or_else(row);
   hold.ok_or(Denied::NotOnThisPlatform)
}

fn only_on(built_for: bool, hold: Hold) -> Result<Hold, Denied> {
   built_for.then_some(hold).ok_or(Denied::NotOnThisPlatform)
}

fn within<T: PartialOrd>(
   allowed: RangeInclusive<T>,
   value: T,
   hold: fn(T) -> Hold,
) -> Result<Hold, Denied> {
   if allowed.contains(&value) {
      Ok(hold(value))
   } else {
      Err(Denied::Failed)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn values_stay_in_their_range() {
      let most = reactions::MOST;
      let fine = [
         Tweak::QuickReactions(1),
         Tweak::QuickReactions(most),
         Tweak::SoundVolume(0),
         Tweak::SoundVolume(100),
         Tweak::StreamHeight(144),
         Tweak::StreamHeight(2160),
         Tweak::StreamKilobits(500),
         Tweak::StreamKilobits(50_000),
         Tweak::StreamRate(5),
         Tweak::StreamRate(144),
      ];
      for tweak in fine {
         assert!(hold_for(tweak).is_ok(), "{tweak:?}");
      }
      let wrong = [
         Tweak::QuickReactions(0),
         Tweak::QuickReactions(most + 1),
         Tweak::SoundVolume(101),
         Tweak::StreamHeight(143),
         Tweak::StreamHeight(2161),
         Tweak::StreamKilobits(499),
         Tweak::StreamKilobits(50_001),
         Tweak::StreamRate(4),
         Tweak::StreamRate(145),
      ];
      for tweak in wrong {
         assert!(matches!(hold_for(tweak), Err(Denied::Failed)), "{tweak:?}");
      }
   }

   #[test]
   fn platforms_refuse_what_they_do_not_have() {
      let refuses = |tweak| matches!(hold_for(tweak), Err(Denied::NotOnThisPlatform));
      assert!(refuses(Tweak::NoHaptics));
      assert_eq!(refuses(Tweak::NativeTitlebar), !LINUX);
      assert_eq!(refuses(Tweak::VoiceUnblock), !WINDOWS);
      assert_eq!(refuses(Tweak::SharperStreamsNvidia), !WINDOWS);
      assert_eq!(refuses(Tweak::ReplyPingOff), !X86);
   }

   #[test]
   fn hidden_things_go_by_name() {
      assert!(matches!(hidden("composer.gift"), Ok(Hold::HiddenGift)));
      assert!(matches!(hidden("dm.call"), Ok(Hold::HiddenCalls)));
      assert!(matches!(hidden("avatars"), Ok(Hold::CoveredAvatars)));
      assert!(matches!(
         hidden("image-metadata"),
         Ok(Hold::StrippedImageMetadata)
      ));
      assert!(matches!(
         hidden("image-metadata.toasts"),
         Ok(Hold::AnnouncedImageMetadata)
      ));
      assert!(matches!(hidden("nothing"), Err(Denied::NotOnThisPlatform)));
   }
}
