pub(crate) use super::bindings::velacord::api::base::Trouble;
use super::{
   Guest,
   bindings::velacord::api::{
      base,
      looks::LookTrouble,
   },
   files::FileTrouble,
};
use crate::{
   AudioRefusal,
   CommandDenied,
   Denied,
   LookDenied,
   NavigationRefusal,
   Platform,
   PresenceRefusal,
   RecordingRefusal,
   ShareRefusal,
   StreamRefusal,
   VoiceRefusal,
   discord::ApiFault,
   favorites::FavoritesTrouble,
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

impl From<FavoritesTrouble> for Trouble {
   fn from(err: FavoritesTrouble) -> Self {
      match err {
         FavoritesTrouble::NoSession => Self::NotReady,
         FavoritesTrouble::Network => Self::Offline,
         FavoritesTrouble::Unreadable => Self::Invalid,
      }
   }
}

impl From<FileTrouble> for Trouble {
   fn from(err: FileTrouble) -> Self {
      match err {
         FileTrouble::BadName => Self::Invalid,
         FileTrouble::TooLarge | FileTrouble::Full => Self::TooBig,
         FileTrouble::Disk => Self::Failed,
      }
   }
}

impl From<LookDenied> for LookTrouble {
   fn from(err: LookDenied) -> Self {
      match err {
         LookDenied::NotOnThisPlatform => Self::OtherSystem,
         LookDenied::Failed(why) => Self::Failed(why),
      }
   }
}
