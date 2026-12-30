use velacord_sdk::{
   Tree,
   coding,
   commands,
   commands::{
      Call,
      Field,
      Given,
      Slash,
      Takes,
   },
   screen,
   web,
   web::Missed,
};

const LONGEST_SUMMARY: usize = 900;

velacord_sdk::options! {
   language = line("en"),
      "Wikipedia language",
      "The language code of the Wikipedia to search, like en, de, fr or es";
}

fn its_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn shared(invocation: &Call) -> bool {
   invocation
      .given
      .iter()
      .any(|argument| argument.0 == "share" && matches!(argument.1, Given::Truth(true)))
}

fn language(typed: Option<String>) -> String {
   let picked = typed
      .filter(|code| !code.is_empty())
      .unwrap_or_else(|| Options::load().language)
      .trim()
      .to_lowercase();
   let fine = (2..=12).contains(&picked.len())
      && picked
         .chars()
         .all(|letter| letter.is_ascii_lowercase() || letter == '-');
   if fine { picked } else { "en".to_owned() }
}

fn clip(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= most {
      return flat;
   }
   let cut: String = flat.chars().take(most).collect();
   let sentence = cut.rfind(". ").map_or(cut.as_str(), |end| &cut[..=end]);
   format!("{} …", sentence.trim_end())
}

async fn best_title(query: &str, code: &str) -> Result<Option<String>, Missed> {
   let url = format!(
      "https://{code}.wikipedia.org/w/api.php?action=opensearch&limit=1&namespace=0&format=json&search={}",
      coding::percent(query)
   );
   let json = web::load::<Tree>(url).await?;
   Ok(json
      .items()
      .get(1)
      .and_then(|titles| titles.items().into_iter().next())
      .and_then(|title| title.as_text()))
}

async fn summary(query: &str, code: &str) -> Result<Option<String>, Missed> {
   let Some(title) = best_title(query, code).await? else {
      return Ok(None);
   };
   let url = format!(
      "https://{code}.wikipedia.org/api/rest_v1/page/summary/{}",
      coding::percent(&title.replace(' ', "_"))
   );
   let json = web::load::<Tree>(url).await?;
   let heading = json.word("title").unwrap_or(title);
   let Some(extract) = json.word("extract") else {
      return Ok(None);
   };
   let link = json
      .at("content_urls")
      .and_then(|urls| urls.at("desktop"))
      .and_then(|desktop| desktop.word("page"))
      .unwrap_or_else(|| {
         format!(
            "https://{code}.wikipedia.org/wiki/{}",
            coding::percent(&heading.replace(' ', "_"))
         )
      });
   let kind = json.word("type").unwrap_or_default();
   let mut text = format!("📚 **{heading}**\n{}", clip(&extract, LONGEST_SUMMARY));
   if kind == "disambiguation" {
      text.push_str("\nThis word has several meanings, the page lists them all.");
   }
   text.push_str(&format!("\n<{link}>"));
   Ok(Some(text))
}

struct WikiSearch;

#[velacord_sdk::plugin(
   options: Options,
   description: "Adds /wiki, which shows a short Wikipedia summary of any topic with a link, only to you unless you share it",
   warning: "Sends the topic you look up to Wikipedia",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for WikiSearch {
   async fn start() -> Result<(), String> {
      Slash::new("wiki", "Look up a topic on Wikipedia")
         .asks([
            Field::text("topic", "What to look up").needed().up_to(200),
            Field::text(
               "language",
               "Language code like en, de or fr, if not the one from the settings",
            )
            .up_to(12),
            Field::new(
               Takes::Truth,
               "share",
               "Send the summary in chat for everyone. Off shows it only to you",
            ),
         ])
         .needed(0u32)?;
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let Some(topic) = its_text(&invocation, "topic").filter(|topic| !topic.is_empty()) else {
         screen::toast("Type a topic to look up");
         return commands::Answer::Nothing;
      };
      let code = language(its_text(&invocation, "language"));
      match summary(&topic, &code).await {
         Ok(Some(text)) => {
            if shared(&invocation) {
               commands::Answer::Send(text)
            } else {
               commands::Answer::Reply(text)
            }
         },
         Ok(None) | Err(Missed::Nothing) => {
            screen::toast("Wikipedia has no page for that");
            commands::Answer::Nothing
         },
         Err(failure) => {
            screen::toast(failure.sentence());
            commands::Answer::Nothing
         },
      }
   }
}
