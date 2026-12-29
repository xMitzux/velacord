pub(crate) use super::bindings::velacord::api::base::Trouble;
use super::{
   Guest,
   bindings::velacord::api::{
      base,
      looks::LookTrouble,
   },
   files::FileError,
};
use crate::{
   AudioRefusal,
   CommandDenied,
   Denied,
   LookError,
   NavigationRefusal,
   Platform,
   PresenceRefusal,
   RecordingRefusal,
   ShareRefusal,
   StreamRefusal,
   VoiceRefusal,
   discord::ApiFault,
   favorites::FavoritesError,
   lists::RuleError,
};

impl base::Host for Guest {}

pub(crate) fn platform() -> Result<&'static dyn Platform, Trouble> {
   crate::platform().ok_or(Trouble::OtherSystem)
}

impl From<Denied> for Trouble {
   fn from(refusal: Denied) -> Self {
      match refusal {
         Denied::NotOnThisPlatform => Self::OtherSystem,
         Denied::NotFoundInThisBuild => Self::OtherBuild,
         Denied::Failed => Self::Failed,
      }
   }
}

impl From<AudioRefusal> for Trouble {
   fn from(refusal: AudioRefusal) -> Self {
      match refusal {
         AudioRefusal::NotOnThisPlatform => Self::OtherSystem,
         AudioRefusal::Unreadable => Self::Invalid,
         AudioRefusal::Busy => Self::Busy,
         AudioRefusal::Failed => Self::Failed,
      }
   }
}

impl From<NavigationRefusal> for Trouble {
   fn from(refusal: NavigationRefusal) -> Self {
      match refusal {
         NavigationRefusal::NotOnThisPlatform => Self::OtherSystem,
         NavigationRefusal::TooFast => Self::TooSoon,
         NavigationRefusal::Failed => Self::Failed,
      }
   }
}

impl From<PresenceRefusal> for Trouble {
   fn from(refusal: PresenceRefusal) -> Self {
      match refusal {
         PresenceRefusal::NotOnThisPlatform => Self::OtherSystem,
         PresenceRefusal::NoRichPresence => Self::NotReady,
         PresenceRefusal::Refused => Self::NotAllowed,
         PresenceRefusal::BadApplication => Self::Invalid,
         PresenceRefusal::Failed => Self::Failed,
      }
   }
}

impl From<RecordingRefusal> for Trouble {
   fn from(refusal: RecordingRefusal) -> Self {
      match refusal {
         RecordingRefusal::NotOnThisPlatform => Self::OtherSystem,
         RecordingRefusal::Busy => Self::Busy,
         RecordingRefusal::NothingYet => Self::NotReady,
         RecordingRefusal::Failed => Self::Failed,
      }
   }
}

impl From<ShareRefusal> for Trouble {
   fn from(refusal: ShareRefusal) -> Self {
      match refusal {
         ShareRefusal::NotOnThisPlatform => Self::OtherSystem,
         ShareRefusal::NotReady => Self::NotReady,
         ShareRefusal::Gone => Self::Gone,
         ShareRefusal::Failed => Self::Failed,
      }
   }
}

impl From<StreamRefusal> for Trouble {
   fn from(refusal: StreamRefusal) -> Self {
      match refusal {
         StreamRefusal::Unavailable => Self::OtherBuild,
         StreamRefusal::NoWindow => Self::Failed,
         StreamRefusal::Refused => Self::NotAllowed,
      }
   }
}

impl From<VoiceRefusal> for Trouble {
   fn from(refusal: VoiceRefusal) -> Self {
      match refusal {
         VoiceRefusal::NotOnThisPlatform => Self::OtherSystem,
         VoiceRefusal::NotReady => Self::NotReady,
         VoiceRefusal::Failed => Self::Failed,
      }
   }
}

impl From<CommandDenied> for Trouble {
   fn from(refusal: CommandDenied) -> Self {
      match refusal {
         CommandDenied::Taken => Self::Invalid,
         CommandDenied::NotOnThisPlatform => Self::OtherSystem,
      }
   }
}

impl From<RuleError> for Trouble {
   fn from(err: RuleError) -> Self {
      match err {
         RuleError::TooMany => Self::TooBig,
      }
   }
}

impl From<ApiFault> for Trouble {
   fn from(err: ApiFault) -> Self {
      match err {
         ApiFault::NoSession => Self::NotReady,
         ApiFault::Path { .. } => Self::Invalid,
         _ => Self::Offline,
      }
   }
}

impl From<FavoritesError> for Trouble {
   fn from(err: FavoritesError) -> Self {
      match err {
         FavoritesError::NoSession => Self::NotReady,
         FavoritesError::Network => Self::Offline,
         FavoritesError::Unreadable => Self::Invalid,
      }
   }
}

impl From<FileError> for Trouble {
   fn from(err: FileError) -> Self {
      match err {
         FileError::BadName => Self::Invalid,
         FileError::TooLarge | FileError::Full => Self::TooBig,
         FileError::Disk => Self::Failed,
      }
   }
}

impl From<LookError> for LookTrouble {
   fn from(err: LookError) -> Self {
      match err {
         LookError::NotOnThisPlatform => Self::OtherSystem,
         LookError::Failed(why) => Self::Failed(why),
      }
   }
}
