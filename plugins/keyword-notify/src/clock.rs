const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY: u64 = 86_400;

pub const fn time_of(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

pub const fn first_id_at(time: u64) -> u64 {
   time.saturating_sub(DISCORD_EPOCH) << 22
}

const fn is_leap(year: u64) -> bool {
   year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

const fn days_in(year: u64, month: usize) -> u64 {
   match month {
      2 if is_leap(year) => 29,
      2 => 28,
      4 | 6 | 9 | 11 => 30,
      _ => 31,
   }
}

pub fn in_utc(time: u64) -> String {
   let seconds = time / 1000;
   let mut days = seconds / DAY;
   let mut year = 1970;
   loop {
      let length = if is_leap(year) { 366 } else { 365 };
      if days < length {
         break;
      }
      days -= length;
      year += 1;
   }
   let mut month = 1;
   while days >= days_in(year, month) {
      days -= days_in(year, month);
      month += 1;
   }
   let hour = seconds % DAY / 3600;
   let minute = seconds % 3600 / 60;
   format!(
      "{year}-{month:02}-{:02} {hour:02}:{minute:02} UTC",
      days + 1
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn writes_the_date_in_utc() {
      assert_eq!(in_utc(0), "1970-01-01 00:00 UTC");
      assert_eq!(in_utc(1_709_164_799_000), "2024-02-28 23:59 UTC");
      assert_eq!(in_utc(1_709_164_800_000), "2024-02-29 00:00 UTC");
      assert_eq!(in_utc(1_798_329_600_000), "2026-12-27 00:00 UTC");
   }

   #[test]
   fn message_ids_carry_their_time() {
      let time = 1_798_329_600_000;
      assert_eq!(time_of(first_id_at(time)), time);
   }
}
