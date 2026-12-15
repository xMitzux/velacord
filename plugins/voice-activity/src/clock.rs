use crate::velacord::plugin::host::{
   local_offset,
};

const DAY_MS: i64 = 86_400_000;

fn shifted(at: u64) -> i64 {
   let offset = local_offset(at).unwrap_or(0);
   i64::try_from(at)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(offset) * 1000)
}

pub fn day(at: u64) -> i64 {
   shifted(at).div_euclid(DAY_MS)
}

pub fn time(at: u64) -> String {
   let ms = shifted(at).rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

pub fn span(ms: u64) -> String {
   let seconds = ms / 1000;
   if seconds < 60 {
      return format!("{seconds} s");
   }
   let minutes = seconds / 60;
   if minutes < 60 {
      return format!("{minutes} min");
   }
   let hours = minutes / 60;
   if hours < 24 {
      return format!("{hours} h {} min", minutes % 60);
   }
   format!("{} d {} h", hours / 24, hours % 24)
}
