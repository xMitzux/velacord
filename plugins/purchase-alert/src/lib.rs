use std::time::Duration;

use velacord_sdk::{
   FromJson,
   Trouble,
   app,
   rest,
   screen::{
      self,
      Note,
   },
   store,
};

const SEEN: &str = "billing:";
const FIRST_CHECK_MS: u32 = 55_000;
const NOT_READY_RETRY_MS: u32 = 15_000;
const SLEEP_SLICE_MS: u64 = 60_000;
const MIN_INTERVAL_MIN: f64 = 5.0;
const MAX_INTERVAL_MIN: f64 = 240.0;
const DEFAULT_INTERVAL_MIN: f64 = 15.0;
const MAX_COOLDOWN_SECS: f64 = 21_600.0;
const MAX_REMEMBERED: usize = 200;
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const PAYMENTS_PATH: &str = "/users/@me/billing/payments?limit=20";
const SOURCES_PATH: &str = "/users/@me/billing/payment-sources";
const ADVICE: &str = "If this wasn't you, change your password, turn on two-factor authentication and contact Discord support.";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "interval",
      title = "Check every (minutes)",
      about = "How often to look at your purchases and payment methods, from 5 to 240",
      usual = 15.0
   )]
   interval: f64,
   #[option(
      key = "methods",
      title = "New payment methods",
      about = "Also tell you when a card or PayPal account is added to your Discord",
      usual = true
   )]
   methods:  bool,
}

#[derive(velacord_sdk::FromJson)]
struct Payment {
   id:          u64,
   amount:      Option<i64>,
   currency:    Option<String>,
   description: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Source {
   id:     u64,
   #[json(name = "type")]
   kind:   Option<i64>,
   brand:  Option<String>,
   last_4: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Seen {
   payments: Option<Vec<u64>>,
   sources:  Option<Vec<u64>>,
   since:    Option<u64>,
}

fn made_after(id: u64, since: u64) -> bool {
   (id >> 22) + DISCORD_EPOCH_MS > since
}

enum Fetched<T> {
   Got(T),
   Skip,
   NotReady,
   RateLimited(u64),
}

enum Checked {
   Done,
   NotReady,
   RateLimited(u64),
}

fn whole_ms(seconds: f64) -> u64 {
   let nanos = Duration::try_from_secs_f64(seconds)
      .unwrap_or_default()
      .as_nanos();
   u64::try_from(nanos.div_ceil(1_000_000)).unwrap_or(u64::MAX)
}

fn interval_ms(minutes: f64) -> u64 {
   let chosen = Some(minutes)
      .filter(|minutes| minutes.is_finite())
      .unwrap_or(DEFAULT_INTERVAL_MIN);
   whole_ms(chosen.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN) * 60.0)
}

fn cooldown_ms(retry_after: f64) -> u64 {
   if retry_after.is_finite() {
      whole_ms(retry_after.min(MAX_COOLDOWN_SECS))
   } else {
      0
   }
}

async fn sleep_for(mut remaining: u64) {
   while remaining > 0 {
      let step = remaining.min(SLEEP_SLICE_MS);
      #[expect(clippy::cast_possible_truncation, reason = "a slice fits in u32")]
      app::sleep(step as u32).await;
      remaining -= step;
   }
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil_from_days(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn when(id: u64) -> String {
   let at = (id >> 22) + DISCORD_EPOCH_MS;
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
   let month_name = MONTHS[month];
   let ms = local.rem_euclid(DAY_MS);
   format!(
      "{day} {month_name} {year}, {:02}:{:02}",
      ms / 3_600_000,
      ms / 60_000 % 60
   )
}

fn money(amount: Option<i64>, currency: Option<&str>) -> Option<String> {
   let amount = amount?;
   let currency = currency.unwrap_or("").to_uppercase();
   let whole_units = ["JPY", "KRW", "VND", "CLP", "ISK", "HUF", "TWD"].contains(&currency.as_str());
   let number = if whole_units {
      amount.to_string()
   } else {
      let sign = if amount < 0 { "-" } else { "" };
      let cents = amount.unsigned_abs();
      format!("{sign}{}.{:02}", cents / 100, cents % 100)
   };
   Some(if currency.is_empty() {
      number
   } else {
      format!("{number} {currency}")
   })
}

fn payment_text(payment: &Payment) -> String {
   let what = payment
      .description
      .clone()
      .filter(|text| !text.trim().is_empty())
      .unwrap_or_else(|| "Something".to_owned());
   match money(payment.amount, payment.currency.as_deref()) {
      Some(price) => format!("{what} for {price} on {}. {ADVICE}", when(payment.id)),
      None => format!("{what} on {}. {ADVICE}", when(payment.id)),
   }
}

fn source_text(source: &Source) -> String {
   let kind = match source.kind {
      Some(2) => "A PayPal account".to_owned(),
      _ => {
         match (source.brand.as_deref(), source.last_4.as_deref()) {
            (Some(brand), Some(last)) if !brand.is_empty() => {
               let mut letters = brand.chars();
               let brand = letters
                  .next()
                  .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                  .unwrap_or_default();
               format!("A {brand} card ending in {last}")
            },
            (_, Some(last)) => format!("A card ending in {last}"),
            _ => "A payment method".to_owned(),
         }
      },
   };
   format!("{kind} was added. {ADVICE}")
}

async fn fetch<T: FromJson>(path: &str) -> Fetched<Vec<T>> {
   let response = match rest::get(path.to_owned()).await {
      Ok(response) => response,
      Err(Trouble::NotReady) => return Fetched::NotReady,
      Err(err) => {
         app::warn(&format!("purchase-alert: {path}: {err:?}"));
         return Fetched::Skip;
      },
   };
   if response.status == 429 {
      let cooldown = response
         .read::<RateLimit>()
         .map_or(0, |limit| cooldown_ms(limit.retry_after));
      return Fetched::RateLimited(cooldown);
   }
   if response.status != 200 {
      app::warn(&format!("purchase-alert: {path}: HTTP {}", response.status));
      return Fetched::Skip;
   }
   match response.read::<Vec<T>>() {
      Some(list) => Fetched::Got(list),
      None => {
         app::warn(&format!("purchase-alert: {path}: unexpected answer"));
         Fetched::Skip
      },
   }
}

fn remember(old: Option<Vec<u64>>, fresh: impl Iterator<Item = u64>) -> Vec<u64> {
   let mut ids = old.unwrap_or_default();
   for id in fresh {
      if !ids.contains(&id) {
         ids.push(id);
      }
   }
   if ids.len() > MAX_REMEMBERED {
      ids.drain(..ids.len() - MAX_REMEMBERED);
   }
   ids
}

async fn check() -> Checked {
   let Some(me) = app::me() else {
      return Checked::NotReady;
   };
   let key = format!("{SEEN}{me}");
   let mut seen = store::load::<Seen>(&key).unwrap_or_default();
   let first_look = seen.since.is_none();
   let since = *seen.since.get_or_insert_with(app::clock);
   match fetch::<Payment>(PAYMENTS_PATH).await {
      Fetched::Got(payments) => {
         if app::me() != Some(me) {
            return Checked::NotReady;
         }
         if let Some(known) = seen.payments.as_ref().filter(|_| !first_look) {
            for payment in payments
               .iter()
               .filter(|payment| !known.contains(&payment.id) && made_after(payment.id, since))
            {
               screen::notify(
                  &Note::new(
                     "A purchase was made on your account",
                     &payment_text(payment),
                  )
                  .stay(),
               );
            }
         }
         seen.payments = Some(remember(
            seen.payments.take(),
            payments.iter().map(|payment| payment.id),
         ));
      },
      Fetched::Skip => {},
      Fetched::NotReady => return Checked::NotReady,
      Fetched::RateLimited(cooldown) => return Checked::RateLimited(cooldown),
   }
   match fetch::<Source>(SOURCES_PATH).await {
      Fetched::Got(sources) => {
         if app::me() != Some(me) {
            return Checked::NotReady;
         }
         if let Some(known) = seen.sources.as_ref().filter(|_| !first_look)
            && Options::load().methods
         {
            for source in sources
               .iter()
               .filter(|source| !known.contains(&source.id) && made_after(source.id, since))
            {
               screen::notify(
                  &Note::new(
                     "A payment method was added to your account",
                     &source_text(source),
                  )
                  .stay(),
               );
            }
         }
         seen.sources = Some(remember(
            seen.sources.take(),
            sources.iter().map(|source| source.id),
         ));
      },
      Fetched::Skip => {},
      Fetched::NotReady => return Checked::NotReady,
      Fetched::RateLimited(cooldown) => return Checked::RateLimited(cooldown),
   }
   if let Err(err) = store::save(&key, &seen) {
      app::warn(&format!("purchase-alert: saving: {err:?}"));
   }
   Checked::Done
}

struct PurchaseAlert;

#[velacord_sdk::plugin(
   options: Options,
   description: "Tells you when something is bought with your Discord account or a new payment method is added",
   version: "1.0.4",
   author: "Velacord",
   warning: "Reads your purchases and payment methods from Discord every 15 minutes by default. Only their IDs are saved on this PC",
)]
impl Plugin for PurchaseAlert {
   async fn start() -> Result<(), String> {
      app::later(0u32, 0);
      Ok(())
   }

   async fn later(_tag: u32, _id: u64) {
      app::sleep(FIRST_CHECK_MS).await;
      loop {
         match check().await {
            Checked::Done => sleep_for(interval_ms(Options::load().interval)).await,
            Checked::NotReady => app::sleep(NOT_READY_RETRY_MS).await,
            Checked::RateLimited(cooldown) => {
               sleep_for(cooldown.max(interval_ms(Options::load().interval))).await;
            },
         }
      }
   }
}
