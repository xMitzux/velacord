use crate::velacord::plugin::host::{
   now,
};

pub const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

pub const fn snowflake_ms(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH_MS
}

pub fn span(ms: u64) -> String {
   let plural = |count: u64, word: &str| {
      if count == 1 {
         format!("1 {word}")
      } else {
         format!("{count} {word}s")
      }
   };
   let minutes = ms / 60_000;
   if minutes < 1 {
      return plural(ms / 1000, "second");
   }
   if minutes < 60 {
      return plural(minutes, "minute");
   }
   let hours = minutes / 60;
   if hours < 48 {
      return plural(hours, "hour");
   }
   let days = hours / 24;
   if days < 60 {
      return plural(days, "day");
   }
   if days < 730 {
      return plural(days / 30, "month");
   }
   plural(days / 365, "year")
}

pub fn ago(at: u64) -> String {
   let current = now();
   if at >= current {
      return "just now".to_owned();
   }
   format!("{} ago", span(current - at))
}
