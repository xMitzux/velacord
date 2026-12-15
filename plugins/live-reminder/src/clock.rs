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
