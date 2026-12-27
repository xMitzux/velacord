use crate::velacord::plugin::{
   http::{
      Method,
      Request,
      Response,
      fetch,
   },
   json::Value,
};

const BRANDING: &str = "https://sponsor.ajay.app/api/branding?videoID=";
const PICTURE: &str = "https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID=";

#[derive(Clone, Default)]
pub struct Rewording {
   pub title:   Option<String>,
   pub picture: Option<String>,
}

async fn ask(url: String) -> Result<Response, String> {
   let request = Request {
      method: Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   };
   Ok(fetch(request).await?)
}

fn accepted(entry: &Value) -> bool {
   let locked = entry
      .get("locked")
      .and_then(|locked| locked.boolean())
      .unwrap_or(false);
   let votes = entry
      .get("votes")
      .and_then(|votes| votes.integer())
      .unwrap_or(0);
   locked || votes >= 0
}

fn from_uploader(entry: &Value) -> bool {
   entry
      .get("original")
      .and_then(|original| original.boolean())
      .unwrap_or(false)
}

fn favorite(answer: &Value, list: &str) -> Option<Value> {
   answer
      .get(list)?
      .items()
      .into_iter()
      .find(accepted)
      .filter(|entry| !from_uploader(entry))
}

fn readable(title: &str) -> Option<String> {
   let words = title
      .split_whitespace()
      .map(|word| {
         word
            .strip_prefix('>')
            .filter(|rest| !rest.is_empty())
            .unwrap_or(word)
      })
      .collect::<Vec<_>>();
   (!words.is_empty()).then(|| words.join(" "))
}

async fn picture_at(video: &str, second: f64) -> Option<String> {
   let url = format!("{PICTURE}{video}&time={second}");
   let picture = ask(url.clone()).await.ok()?;
   (picture.status == 200 && !picture.body.is_empty()).then_some(url)
}

pub async fn rewording_of(video: &str, with_picture: bool) -> Result<Rewording, String> {
   let response = ask(format!("{BRANDING}{video}")).await?;
   if response.status == 404 {
      return Ok(Rewording::default());
   }
   if response.status != 200 {
      return Err(format!("DeArrow answered with status {}", response.status));
   }
   let answer = String::from_utf8(response.body)
      .ok()
      .and_then(|text| Value::parse(&text))
      .ok_or("DeArrow's answer can't be read")?;
   let title = favorite(&answer, "titles")
      .and_then(|entry| entry.get("title")?.text())
      .and_then(|title| readable(&title));
   let second = favorite(&answer, "thumbnails")
      .filter(|_| with_picture)
      .and_then(|entry| entry.get("timestamp")?.number());
   let picture = match second {
      Some(second) => picture_at(video, second).await,
      None => None,
   };
   Ok(Rewording { title, picture })
}
