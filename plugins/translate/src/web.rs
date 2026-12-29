use velacord_sdk::{
   Tree,
   web::{
      self,
      WebTrouble,
   },
};

pub struct Answer {
   pub status: u16,
   pub json:   Option<Tree>,
}

pub fn escaped(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 2);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

pub async fn ask(request: web::Request) -> Result<Answer, String> {
   match web::fetch(request).await {
      Ok(response) => {
         let text = String::from_utf8_lossy(&response.body);
         Ok(Answer {
            status: response.status,
            json:   Tree::parse(&text),
         })
      },
      Err(WebTrouble::BadUrl) => Err("the address was refused".to_owned()),
      Err(WebTrouble::TooSlow) => Err("no answer in time".to_owned()),
      Err(WebTrouble::TooBig) => Err("the answer was too large".to_owned()),
      Err(WebTrouble::Broken(_)) => Err("no connection".to_owned()),
   }
}
