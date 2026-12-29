use velacord_sdk::{
   Tree,
   Trouble,
   app,
   rest,
};

pub async fn fetch(path: &str, subject: &str) -> Result<Tree, String> {
   let response = rest::get(path.to_owned()).await.map_err(|err| {
      app::warn(&format!("request {path} failed: {err:?}"));
      match err {
         Trouble::NotReady => "Discord is still starting. Try again in a moment.".to_owned(),
         Trouble::Offline => "Discord could not be reached. Try again later.".to_owned(),
         _ => format!("Couldn't load {subject}"),
      }
   })?;
   match response.status {
      200 => {
         response.body.tree().ok_or_else(|| {
            app::warn(&format!("request {path}: unreadable answer"));
            format!("Couldn't read {subject}")
         })
      },
      status => {
         app::warn(&format!("request {path} answered {status}"));
         Err(match status {
            401 | 403 => format!("You don't have access to {subject}"),
            404 => format!("Discord couldn't find {subject}"),
            429 => "Discord asked to slow down. Try again in a few seconds.".to_owned(),
            _ => format!("Couldn't load {subject} right now"),
         })
      },
   }
}
