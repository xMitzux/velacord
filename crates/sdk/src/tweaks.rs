use std::fmt::{
   self,
   Display,
   Formatter,
};

use velacord_sdk_macros::Named;

pub use crate::raw::velacord::api::tweaks::{
   Kept,
   hide,
};
use crate::{
   Id,
   Trouble,
   raw::velacord::api::tweaks,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Tweak {
   CollapseChannels,
   CtrlEnterSend,
   ExpandProfileRoles,
   FavoriteMedia,
   GifPaste,
   HideFriendRequestCount,
   HideMessageRequestCount,
   KeepDmCalls,
   NativeTitlebar,
   NoAfkMove,
   NoAnimationMessageFade,
   NoF1,
   NoHaptics,
   OpenUnloadedUsers,
   QuickDeleteButton,
   ReplyPingExcept,
   ReplyPingOff,
   ReplyPingShift,
   SaveAvatars,
   SharperStreams,
   SharperStreamsNvidia,
   SpotifyKeepActivityWhenIdle,
   SpotifyKeepPlayingInVoice,
   StayAfterForward,
   SuperReactions,
   UnlockStreamQuality,
   VoiceUnblock,
   WheelLineHeight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Dial<'a> {
   QuickReactions(u8),
   ReplyPingFor(Id),
   ReplyPingRole(Id),
   SoundVolume(u8),
   StreamCodec(&'a str, Option<&'a str>),
   StreamHeight(u16),
   StreamKilobits(u32),
   StreamRate(u16),
}

impl Display for Dial<'_> {
   fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
      match self {
         Self::QuickReactions(count) => write!(out, "quick-reactions-{count}"),
         Self::ReplyPingFor(person) => write!(out, "reply-ping-for-{person}"),
         Self::ReplyPingRole(role) => write!(out, "reply-ping-role-{role}"),
         Self::SoundVolume(percent) => write!(out, "sound-volume-{percent}"),
         Self::StreamCodec(first, then) => {
            write!(out, "stream-codec-{first}-{}", then.unwrap_or("none"))
         },
         Self::StreamHeight(pixels) => write!(out, "stream-height-{pixels}"),
         Self::StreamKilobits(rate) => write!(out, "stream-kilobits-{rate}"),
         Self::StreamRate(frames) => write!(out, "stream-rate-{frames}"),
      }
   }
}

pub fn take(tweak: impl AsRef<str>) -> Result<Kept, Trouble> {
   tweaks::take(tweak.as_ref())
}

pub fn turn(dial: Dial<'_>) -> Result<Kept, Trouble> {
   tweaks::take(&dial.to_string())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn dials_carry_their_number() {
      assert_eq!(Dial::SoundVolume(40).to_string(), "sound-volume-40");
      assert_eq!(
         Dial::StreamCodec("av1", None).to_string(),
         "stream-codec-av1-none"
      );
      assert_eq!(
         Dial::StreamCodec("av1", Some("h264")).to_string(),
         "stream-codec-av1-h264"
      );
      assert_eq!(Tweak::NoF1.name(), "no-f1");
   }
}
