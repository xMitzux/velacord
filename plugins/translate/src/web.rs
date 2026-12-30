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

pub async fn ask(request: web::Request) -> Result<Answer, String> {
   match web::fetch(request).await {
      Ok(response) => {
         let text = String::from_utf8_lossy(&response.body);
         Ok(Answer {
            status: response.status,
            json:   Tree::parse(&text),
         })
      },
      Err(WebTrouble::BadUrl) => Err("this address isn't allowed".to_owned()),
      Err(WebTrouble::TooSlow) => Err("no answer in time".to_owned()),
      Err(WebTrouble::TooBig) => Err("the answer was too large".to_owned()),
      Err(WebTrouble::Broken(_)) => Err("no connection".to_owned()),
   }
}
