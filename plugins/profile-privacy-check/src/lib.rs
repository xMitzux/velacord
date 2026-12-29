use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data,
   options::{
      self,
      Control,
      OptionRow,
   },
   pattern::{
      Matcher,
      Mode,
   },
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const COMMAND: u32 = 1;
const DIALOG_ROOT: u32 = 2;
const CLOSE: u32 = 3;
const AGAIN: u32 = 4;
const STATUS_FIELD: u64 = 11;
const FINE: u32 = 0x57_F287;
const LOOK: u32 = 0xFE_E75C;
const SHOWN_CHARS: usize = 40;

const EMAIL: &str = r"[a-z0-9._%+\-]+@[a-z0-9\-]+(\.[a-z0-9\-]+)*\.[a-z]{2,}";
const PHONE: &str = r"(\+|\b00)?\d[\d \-./()]{7,18}\d";
const AGE: &str = r"(\b(i['’]?m|i am|age:?|aged)\s*\d{1,2}\b(?!\s*(%|k\b|cm|kg|ft|h\b|min|mins|hours|\.\d|'|’)))|(\b\d{1,2}\s*(y/o|yo|yrs?|years? old|jahre alt|jahre|j\.)(?![a-z]))";
const BORN: &str = r"\b(born( in| on)?|geboren|jahrgang|b\.|class of)\s*('?\d{2}\b|\d{4}\b)";
const DATE_NUMBERS: &str = r"\b(0?[1-9]|[12]\d|3[01])[./\-](0?[1-9]|1[0-2])[./\-](\d{4}|\d{2})\b";
const DATE_DAY_MONTH: &str = r"\b(0?[1-9]|[12]\d|3[01])(st|nd|rd|th|\.)?\s+(of\s+)?(january|february|march|april|may|june|july|august|september|october|november|december|januar|februar|märz|mai|juni|juli|oktober|dezember|jan|feb|mar|apr|jun|jul|aug|sept|sep|oct|okt|nov|dec|dez)\b";
const DATE_MONTH_DAY: &str = r"\b(january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sept|sep|oct|nov|dec)\.?\s+(0?[1-9]|[12]\d|3[01])(st|nd|rd|th)?\b";
const BIRTHDAY: &str = r"\b(bday|b-day|birthday|geburtstag)\b|🎂";
const STREET: &str = r"\b\d{1,5}\s+([a-z]+\s+){1,3}(street|st\.|avenue|ave|road|rd|lane|ln|drive|dr|boulevard|blvd|court|ct|way|place)\b";
const STRASSE: &str =
   r"\b[a-zäöüß\-]+(straße|strasse|str\.|weg|gasse|allee|platz|ring)\s+\d{1,4}[a-z]?\b";
const SCHOOL: &str = r"\b(high ?school|middle school|elementary|primary school|secondary school|school|grade \d{1,2}|\d{1,2}(st|nd|rd|th) grade|freshman|sophomore|gymnasium|realschule|gesamtschule|grundschule|hauptschule|oberschule|berufsschule|klasse \d{1,2}|\d{1,2}\.\s?klasse|university of [a-z]+|college)\b";
const SOCIAL: &str = r"\b(instagram\.com|instagr\.am|tiktok\.com|twitter\.com|x\.com|snapchat\.com|facebook\.com|fb\.com|youtube\.com|youtu\.be|twitch\.tv|reddit\.com|github\.com|steamcommunity\.com|linkedin\.com|threads\.net|bsky\.app|linktr\.ee|carrd\.co|guns\.lol|open\.spotify\.com)\b|\b(ig|insta|snap|sc|tiktok|tt|twitter|yt|twitch)\s*[:\-]\s*@?[a-z0-9._]{2,}";

#[derive(Default)]
struct Profile {
   username:    String,
   global_name: String,
   bio:         String,
   pronouns:    String,
   custom:      Option<String>,
   connections: Option<Vec<Connection>>,
}

struct Connection {
   kind:    String,
   name:    String,
   visible: bool,
}

struct Area {
   title:    &'static str,
   findings: Vec<String>,
   notes:    Vec<String>,
}

struct Shown {
   _nodes:   Vec<Node>,
   _mounted: screen::Shown,
}

thread_local! {
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static COMMAND_HANDLE: RefCell<Option<Command>> = const { RefCell::new(None) };
   static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn text_of(json: &Tree, key: &str) -> Option<String> {
   json
      .field(key)
      .filter(|value| value.sort() == data::Kind::Text)
      .and_then(|value| value.as_text())
      .filter(|text| !text.trim().is_empty())
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

fn field(bytes: &[u8], wanted: u64) -> Option<Option<&[u8]>> {
   let mut at = 0;
   let mut found = None;
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => {
            varint(bytes, &mut at)?;
         },
         1 => at += 8,
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            let body = bytes.get(at..end)?;
            if number == wanted {
               found = Some(body);
            }
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

fn custom_status_in(proto: &str) -> Option<String> {
   let bytes = decode_base64(proto)?;
   let status = field(&bytes, STATUS_FIELD)??;
   let custom = field(status, 2)??;
   let text = field(custom, 1)??;
   Some(String::from_utf8_lossy(text).into_owned()).filter(|text| !text.trim().is_empty())
}

enum Failure {
   NotReady,
   Network,
   Slow(u64),
   Refused,
   Other,
}

async fn fetch(path: &str) -> Result<Tree, Failure> {
   match rest::get(path.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         response.body.tree().ok_or(Failure::Other)
      },
      Ok(response) => {
         app::warn(&format!(
            "profile-privacy-check: {path} answered {}",
            response.status
         ));
         match response.status {
            429 => {
               let wait = response
                  .body
                  .tree()
                  .and_then(|body| body.number("retry_after"))
                  .map_or(5, |seconds| seconds.ceil().max(1.0) as u64);
               Err(Failure::Slow(wait))
            },
            401 | 403 => Err(Failure::Refused),
            _ => Err(Failure::Other),
         }
      },
      Err(err) => {
         app::warn(&format!("profile-privacy-check: {path}: {err:?}"));
         Err(match err {
            Trouble::NotReady => Failure::NotReady,
            Trouble::Offline => Failure::Network,
            _ => Failure::Other,
         })
      },
   }
}

fn failure_text(failure: &Failure) -> String {
   match failure {
      Failure::NotReady => "Discord isn't ready yet. Try again in a moment".to_owned(),
      Failure::Network => "Couldn't reach Discord. Check your connection and try again".to_owned(),
      Failure::Slow(seconds) => {
         format!("Discord asks to slow down. Try again in {seconds} seconds")
      },
      Failure::Refused => "Discord didn't let the check read your profile".to_owned(),
      Failure::Other => "Couldn't load your profile. Please try again".to_owned(),
   }
}

fn connection_label(kind: &str) -> String {
   let known = match kind {
      "steam" => "Steam",
      "xbox" => "Xbox",
      "playstation" | "playstation-stg" => "PlayStation",
      "spotify" => "Spotify",
      "github" => "GitHub",
      "twitch" => "Twitch",
      "youtube" => "YouTube",
      "reddit" => "Reddit",
      "twitter" => "X",
      "tiktok" => "TikTok",
      "instagram" => "Instagram",
      "facebook" => "Facebook",
      "battlenet" => "Battle.net",
      "riotgames" => "Riot Games",
      "leagueoflegends" => "League of Legends",
      "epicgames" => "Epic Games",
      "ebay" => "eBay",
      "paypal" => "PayPal",
      "crunchyroll" => "Crunchyroll",
      "domain" => "Website",
      "bungie" => "Bungie",
      "roblox" => "Roblox",
      "bluesky" => "Bluesky",
      "mastodon" => "Mastodon",
      "amazon-music" => "Amazon Music",
      _ => "",
   };
   if !known.is_empty() {
      return known.to_owned();
   }
   let mut letters = kind.chars();
   letters.next().map_or_else(String::new, |first| {
      first.to_uppercase().chain(letters).collect()
   })
}

async fn load_profile() -> Result<Profile, Failure> {
   let Some(me) = app::me() else {
      return Err(Failure::NotReady);
   };
   let account = fetch("/users/@me").await?;
   let mut profile = Profile {
      username: text_of(&account, "username").unwrap_or_default(),
      global_name: text_of(&account, "global_name").unwrap_or_default(),
      bio: text_of(&account, "bio").unwrap_or_default(),
      ..Profile::default()
   };
   match fetch(&format!("/users/{me}/profile")).await {
      Ok(full) => {
         if let Some(details) = full.at("user_profile") {
            if let Some(bio) = text_of(&details, "bio") {
               profile.bio = bio;
            }
            if let Some(pronouns) = text_of(&details, "pronouns") {
               profile.pronouns = pronouns;
            }
         }
         if let Some(user) = full.at("user")
            && profile.bio.is_empty()
            && let Some(bio) = text_of(&user, "bio")
         {
            profile.bio = bio;
         }
      },
      Err(Failure::Slow(seconds)) => return Err(Failure::Slow(seconds)),
      Err(_) => {},
   }
   profile.connections = fetch("/users/@me/connections").await.ok().map(|list| {
      list
         .items()
         .iter()
         .map(|item| {
            Connection {
               kind:    text_of(item, "type").unwrap_or_default(),
               name:    text_of(item, "name").unwrap_or_default(),
               visible: item.whole("visibility") == Some(1),
            }
         })
         .collect()
   });
   profile.custom = fetch("/users/@me/settings-proto/1")
      .await
      .ok()
      .and_then(|body| body.text("settings"))
      .and_then(|proto| custom_status_in(&proto));
   Ok(profile)
}

fn pattern(source: &str) -> Option<Matcher> {
   match Matcher::new(source, Mode::EVERY | Mode::ANY_CASE | Mode::UNICODE) {
      Ok(pattern) => Some(pattern),
      Err(err) => {
         app::warn(&format!("profile-privacy-check: pattern failed: {err}"));
         None
      },
   }
}

fn matches(source: &str, text: &str) -> Vec<String> {
   let Some(pattern) = pattern(source) else {
      return Vec::new();
   };
   pattern
      .hits(text)
      .iter()
      .filter_map(|found| {
         let start = usize::try_from(found.whole.start).ok()?;
         let end = usize::try_from(found.whole.end).ok()?;
         text.get(start..end).map(|piece| piece.trim().to_owned())
      })
      .filter(|piece| !piece.is_empty())
      .collect()
}

fn quoted(piece: &str) -> String {
   if piece.chars().count() > SHOWN_CHARS {
      let cut = piece.chars().take(SHOWN_CHARS).collect::<String>();
      format!("\u{201c}{cut}\u{2026}\u{201d}")
   } else {
      format!("\u{201c}{piece}\u{201d}")
   }
}

fn first_quoted(found: &[String]) -> String {
   let mut list = Vec::new();
   for piece in found {
      if !list.contains(piece) {
         list.push(piece.clone());
      }
   }
   list
      .iter()
      .take(3)
      .map(|piece| quoted(piece))
      .collect::<Vec<_>>()
      .join(", ")
}

fn phone_numbers(text: &str) -> Vec<String> {
   matches(PHONE, text)
      .into_iter()
      .filter(|piece| {
         let digits = piece.chars().filter(char::is_ascii_digit).count();
         (9..=15).contains(&digits) && matches(DATE_NUMBERS, piece).is_empty()
      })
      .collect()
}

fn scan(text: &str) -> Vec<String> {
   if text.trim().is_empty() {
      return Vec::new();
   }
   let mut findings = Vec::new();
   let mut add = |found: Vec<String>, what: &str| {
      if !found.is_empty() {
         findings.push(format!("{what}: {}", first_quoted(&found)));
      }
   };
   add(matches(EMAIL, text), "Looks like an email address");
   add(phone_numbers(text), "Looks like a phone number");
   add(matches(AGE, text), "Looks like your age");
   add(matches(BORN, text), "Looks like your birth year");
   let mut dates = matches(DATE_NUMBERS, text);
   dates.extend(matches(DATE_DAY_MONTH, text));
   dates.extend(matches(DATE_MONTH_DAY, text));
   dates.extend(matches(BIRTHDAY, text));
   add(dates, "Looks like a birthday or date");
   let mut streets = matches(STREET, text);
   streets.extend(matches(STRASSE, text));
   add(streets, "Looks like a street address");
   add(matches(SCHOOL, text), "Mentions a school or grade");
   add(matches(SOCIAL, text), "Links to another social profile");
   findings
}

fn areas(profile: &Profile) -> Vec<Area> {
   let mut list = Vec::new();
   list.push(Area {
      title:    "Bio",
      findings: scan(&profile.bio),
      notes:    vec![if profile.bio.trim().is_empty() {
         "You have no bio.".to_owned()
      } else {
         "Anyone who opens your profile can read your bio.".to_owned()
      }],
   });
   let mut name_findings = Vec::new();
   for (label, text) in [
      ("Pronouns", &profile.pronouns),
      ("Display name", &profile.global_name),
      ("Username", &profile.username),
   ] {
      for finding in scan(text) {
         name_findings.push(format!("{label}: {finding}"));
      }
   }
   let mut name_notes = Vec::new();
   if !profile.global_name.is_empty() {
      name_notes.push(format!("Display name: {}", profile.global_name));
   }
   if !profile.username.is_empty() {
      name_notes.push(format!("Username: {}", profile.username));
   }
   if !profile.pronouns.is_empty() {
      name_notes.push(format!("Pronouns: {}", profile.pronouns));
   }
   name_notes.push(
      "Whether a name is your real name can't be checked. If it is your full real name, consider a nickname."
         .to_owned(),
   );
   list.push(Area {
      title:    "Pronouns and name",
      findings: name_findings,
      notes:    name_notes,
   });
   let custom = profile.custom.clone().unwrap_or_default();
   list.push(Area {
      title:    "Custom status",
      findings: scan(&custom),
      notes:    vec![if custom.is_empty() {
         "You have no custom status right now.".to_owned()
      } else {
         format!("Your custom status: {}", quoted(&custom))
      }],
   });
   let (findings, notes) = match &profile.connections {
      None => {
         (Vec::new(), vec![
            "Couldn't load your linked accounts this time.".to_owned(),
         ])
      },
      Some(connections) if connections.is_empty() => {
         (Vec::new(), vec!["You have no linked accounts.".to_owned()])
      },
      Some(connections) => {
         let shown = connections
            .iter()
            .filter(|connection| connection.visible)
            .map(|connection| {
               if connection.name.is_empty() {
                  connection_label(&connection.kind)
               } else {
                  format!(
                     "{} ({})",
                     connection_label(&connection.kind),
                     connection.name
                  )
               }
            })
            .collect::<Vec<_>>();
         let hidden = connections.len() - shown.len();
         let mut notes = Vec::new();
         if hidden > 0 {
            notes.push(if hidden == 1 {
               "1 linked account is hidden from your profile.".to_owned()
            } else {
               format!("{hidden} linked accounts are hidden from your profile.")
            });
         }
         let findings = if shown.is_empty() {
            Vec::new()
         } else {
            notes.push(
               "You can hide them in User Settings, Connections, with Display on profile."
                  .to_owned(),
            );
            vec![format!("Shown on your profile: {}", shown.join(", "))]
         };
         (findings, notes)
      },
   };
   list.push(Area {
      title: "Linked accounts",
      findings,
      notes,
   });
   list
}

fn area_node(area: &Area, nodes: &mut Vec<Node>) -> Option<Node> {
   let worth = !area.findings.is_empty();
   let card = build::card(Some(area.title), Some(if worth { LOOK } else { FINE }))?;
   let head = build::row(0, Gap::Small)?;
   build::add(
      &head,
      build::badge(
         if worth { "Worth a look" } else { "Fine" },
         if worth { LOOK } else { FINE },
      ),
   );
   card.put(&head, None);
   for finding in &area.findings {
      build::add(&card, build::text(finding, Lettering::Normal));
   }
   if !worth {
      build::add(
         &card,
         build::text("Nothing personal found here.", Lettering::Quiet),
      );
   }
   for note in &area.notes {
      build::add(&card, build::text(note, Lettering::Quiet));
   }
   nodes.push(head);
   Some(card)
}

fn show(profile: &Profile) -> Option<()> {
   SHOWN.set(None);
   let list = areas(profile);
   let worth = list.iter().filter(|area| !area.findings.is_empty()).count();
   let root = build::column(DIALOG_ROOT, Gap::Medium)?;
   let mut nodes = Vec::new();
   build::add(
      &root,
      build::text(
         "This check runs on your device. It only reads your own profile from Discord. Server profiles are not checked.",
         Lettering::Quiet,
      ),
   );
   for area in &list {
      if let Some(card) = area_node(area, &mut nodes) {
         root.put(&card, None);
         nodes.push(card);
      }
   }
   let footer = build::row(0, Gap::Small)?;
   let again = build::button(AGAIN, "Check my profile again", ButtonLook::Second)?;
   let close = build::button(CLOSE, "Close", ButtonLook::Main)?;
   footer.put(&again, None);
   footer.put(&close, None);
   let subtitle = match worth {
      0 => "Nothing personal found".to_owned(),
      1 => "1 area is worth a look".to_owned(),
      count => format!("{count} areas are worth a look"),
   };
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Profile privacy check".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("profile-privacy-check: dialog {}", err.name())))
   .ok()?;
   nodes.extend([root, footer, again, close]);
   SHOWN.set(Some(Shown {
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Some(())
}

async fn run_check() {
   if BUSY.replace(true) {
      screen::toast("Still checking your profile");
      return;
   }
   screen::toast("Checking your profile");
   let loaded = load_profile().await;
   BUSY.set(false);
   match loaded {
      Ok(profile) => {
         if show(&profile).is_none() {
            screen::toast("Couldn't open the privacy check");
         }
      },
      Err(failure) => screen::toast(&failure_text(&failure)),
   }
}

struct ProfilePrivacyCheck;

#[velacord_sdk::plugin(
   description: "Checks your bio, name, custom status and linked accounts for personal details like your age, birthday, phone number or address",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ProfilePrivacyCheck {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:         "check".to_owned(),
         title:       "Check my profile".to_owned(),
         about: Some(
            "Looks for personal details in your profile. Only your own profile is read from Discord, nothing is sent anywhere else"
               .to_owned(),
         ),
         control:        Control::Button(None),
      }]);
      match commands::add(
         COMMAND,
         "privacycheck",
         "Checks your profile for personal details others can see",
         None,
         &Form::Words,
      ) {
         Ok(command) => COMMAND_HANDLE.set(Some(command)),
         Err(err) => app::note(&format!("profile-privacy-check: no /privacycheck: {err:?}")),
      }
      Ok(())
   }

   async fn pressed(key: String) {
      if key == "check" {
         run_check().await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      run_check().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (DIALOG_ROOT, Touch::Closed) | (CLOSE, Touch::Pressed) => SHOWN.set(None),
         (AGAIN, Touch::Pressed) => run_check().await,
         _ => {},
      }
   }
}
