pub const DAY: i64 = 86_400;

const DAYS_IN_400_YEARS: i64 = 146_097;
const DAYS_BEFORE_1970: i64 = 719_162;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
   pub year:   i64,
   pub month:  usize,
   pub day:    i64,
   pub hour:   i64,
   pub minute: i64,
   pub second: i64,
}

const fn new_year(year: i64) -> i64 {
   let done = year - 1;
   let leaps = done.div_euclid(4) - done.div_euclid(100) + done.div_euclid(400);
   done * 365 + leaps - DAYS_BEFORE_1970
}

const fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

impl Moment {
   #[must_use]
   pub fn at(secs: i64) -> Self {
      let (days, rest) = (secs.div_euclid(DAY), secs.rem_euclid(DAY));
      let guess = 1970 + (days * 400).div_euclid(DAYS_IN_400_YEARS);
      let early = i64::from(days < new_year(guess));
      let late = i64::from(days >= new_year(guess + 1));
      let year = guess + late - early;
      let (mut month, mut day) = (1, days - new_year(year) + 1);
      for length in month_lengths(year) {
         if day <= length {
            break;
         }
         day -= length;
         month += 1;
      }
      Self {
         year,
         month,
         day,
         hour: rest / 3600,
         minute: rest / 60 % 60,
         second: rest % 60,
      }
   }

   #[must_use]
   pub fn secs(&self) -> i64 {
      let before = month_lengths(self.year)
         .iter()
         .take(self.month - 1)
         .sum::<i64>();
      let days = new_year(self.year) + before + self.day - 1;
      days * DAY + self.hour * 3600 + self.minute * 60 + self.second
   }

   #[must_use]
   pub fn iso(&self) -> String {
      let Self {
         year,
         month,
         day,
         hour,
         minute,
         second,
      } = self;
      format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn known_days_and_the_way_back() {
      for (secs, iso) in [
         (0, "1970-01-01T00:00:00"),
         (-1, "1969-12-31T23:59:59"),
         (951_782_400, "2000-02-29T00:00:00"),
         (4_107_542_399, "2100-02-28T23:59:59"),
         (4_107_542_400, "2100-03-01T00:00:00"),
         (1_798_351_869, "2026-12-27T06:11:09"),
         (253_402_300_799, "9999-12-31T23:59:59"),
      ] {
         let moment = Moment::at(secs);
         assert_eq!(moment.iso(), iso);
         assert_eq!(moment.secs(), secs);
      }
   }

   #[test]
   fn days_follow_each_other() {
      let mut last = Moment::at(-800 * 366 * DAY);
      for day in -800 * 366 + 1..800 * 366 {
         let next = Moment::at(day * DAY);
         let (same_month, same_year) = (next.month == last.month, next.year == last.year);
         let expected = match (same_year, same_month) {
            (true, true) => next.day == last.day + 1,
            (true, false) => next.day == 1 && next.month == last.month + 1,
            (false, _) => (next.year, next.month, next.day) == (last.year + 1, 1, 1),
         };
         assert!(expected, "{last:?} then {next:?}");
         last = next;
      }
   }
}
