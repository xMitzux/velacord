macro_rules! refusals {
   ($($name:ident { $($more:ident),* })*) => {$(
      #[derive(Clone, Copy, Debug, PartialEq, Eq)]
      pub enum $name {
         NotOnThisPlatform,
         $($more,)*
      }
   )*};
}

refusals! {
   AudioRefusal { Unreadable, Busy, Failed }
   CommandRefusal { Taken }
   NavigationRefusal { TooFast, Failed }
   PresenceRefusal { NoRichPresence, BadApplication, Refused, Failed }
   RecordingRefusal { Busy, NothingYet, Failed }
   ShareRefusal { NotReady, Gone, Failed }
   UiRefusal { NotFoundInThisBuild, Failed }
   VoiceRefusal { NotReady, Failed }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamRefusal {
   Unavailable,
   NoWindow,
   Refused,
}

#[derive(Clone, Debug)]
pub enum LookError {
   NotOnThisPlatform,
   Failed(String),
}
