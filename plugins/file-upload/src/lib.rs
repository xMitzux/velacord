use velacord_sdk::{
   Tree,
   app,
   coding,
   commands,
   commands::{
      Call,
      Field,
      Given,
      PickedFile,
      Slash,
      Takes,
   },
   screen,
   web,
   web::WebTrouble,
};

const NEST_UPLOAD: &str = "https://nest.rip/api/files/upload";
const NAME_LETTERS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

velacord_sdk::options! {
   service = one_of Service {
      *Zipline "Zipline",
      Nest "Nest",
      WebDav as "webdav" "WebDAV",
   },
      "Upload service",
      "Where /upload puts your files";

   zipline_url = line,
      "Zipline address",
      "The address of your Zipline, like https://files.example.com";

   zipline_token = secret,
      "Zipline token",
      "Found in your Zipline under Manage token";

   nest_token = secret,
      "Nest token",
      "Your Nest API token";

   webdav_folder = line,
      "WebDAV folder",
      "The folder address files are saved to, like https://cloud.example.com/remote.php/dav/files/me/uploads";

   webdav_user = line,
      "WebDAV user name",
      "Leave empty if no login is needed";

   webdav_password = secret,
      "WebDAV password",
      "An app password works best";

   webdav_public = line,
      "WebDAV public address",
      "Where others can open the files, like https://files.example.com. Empty uses the folder address";

   random_name = switch(off),
      "Give files a random name",
      "Hides the original file name, keeps the extension";

   send_now = switch(off),
      "Send the link right away",
      "When off, the link goes into the message box so you can add text first";
}

#[derive(Clone)]
struct Setup {
   service:         Service,
   zipline_url:     String,
   zipline_token:   String,
   nest_token:      String,
   webdav_folder:   String,
   webdav_user:     String,
   webdav_password: String,
   webdav_public:   String,
   random_name:     bool,
   send_now:        bool,
}

impl From<Options> for Setup {
   fn from(options: Options) -> Self {
      Self {
         service:         options.service,
         zipline_url:     options.zipline_url.trim().trim_end_matches('/').to_owned(),
         zipline_token:   options.zipline_token.trim().to_owned(),
         nest_token:      options.nest_token.trim().to_owned(),
         webdav_folder:   options
            .webdav_folder
            .trim()
            .trim_end_matches('/')
            .to_owned(),
         webdav_user:     options.webdav_user.trim().to_owned(),
         webdav_password: options.webdav_password,
         webdav_public:   options
            .webdav_public
            .trim()
            .trim_end_matches('/')
            .to_owned(),
         random_name:     options.random_name,
         send_now:        options.send_now,
      }
   }
}

velacord_sdk::memory! {
   SETUP: Option<Setup>;
   BUSY: bool;
}

fn setup() -> Setup {
   SETUP.with_borrow_mut(|cached| cached.get_or_insert_with(|| Options::load().into()).clone())
}

fn extension(name: &str) -> &str {
   name
      .rfind('.')
      .map(|dot| &name[dot..])
      .filter(|tail| {
         tail.len() > 1
            && tail.len() <= 12
            && tail[1..].bytes().all(|byte| byte.is_ascii_alphanumeric())
      })
      .unwrap_or("")
}

fn random_name(original: &str) -> String {
   let mut seed = app::clock() ^ 0x9E37_79B9_7F4A_7C15;
   let mut out = String::with_capacity(12);
   for _ in 0..10 {
      seed ^= seed << 13;
      seed ^= seed >> 7;
      seed ^= seed << 17;
      let index = usize::try_from(seed % 36).unwrap_or(0);
      out.push(char::from(NAME_LETTERS[index]));
   }
   out.push_str(extension(original));
   out
}

fn safe_name(name: &str) -> String {
   let odd = |letter: char| !letter.is_alphanumeric() && !"._-".contains(letter);
   let name = name.replace(odd, "_");
   if name.bytes().all(|letter| letter == b'.') {
      return "file".to_owned();
   }
   name
}

fn multipart(file: &PickedFile, name: &str) -> (String, Vec<u8>) {
   let boundary = format!(
      "----velacord{:016x}",
      app::clock().wrapping_mul(0x2545_F491_4F6C_DD1D)
   );
   let kind = if file.kind.is_empty() {
      "application/octet-stream"
   } else {
      file.kind.as_str()
   };
   let mut body = Vec::with_capacity(file.bytes.len() + 256);
   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {kind}\r\n\r\n",
         name.replace('"', "_")
      )
      .as_bytes(),
   );
   body.extend_from_slice(&file.bytes);
   body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
   (format!("multipart/form-data; boundary={boundary}"), body)
}

fn reason_for(err: &WebTrouble) -> &'static str {
   match err {
      WebTrouble::BadUrl => "The upload address in the settings doesn't look right.",
      WebTrouble::TooSlow => "The upload took too long.",
      WebTrouble::TooBig => "The file is too big to upload.",
      WebTrouble::Broken(_) => "Couldn't reach the upload service.",
   }
}

fn status_reason(status: u16) -> &'static str {
   match status {
      401 | 403 => "The service said no. Check your token or password.",
      404 => "The upload address wasn't found. Check the settings.",
      413 => "The file is too big for the service.",
      429 => "The service is busy. Try again in a moment.",
      500..=599 => "The service had a problem. Try again later.",
      _ => "The service didn't accept the file.",
   }
}

async fn post(
   url: String,
   token: &str,
   file: &PickedFile,
   name: &str,
) -> Result<web::Answer, &'static str> {
   let (kind, body) = multipart(file, name);
   let response = web::fetch(web::Request {
      method: web::Method::Post,
      url,
      headers: vec![
         ("Authorization".to_owned(), token.to_owned()),
         ("Content-Type".to_owned(), kind),
      ],
      body: Some(body),
   })
   .await
   .map_err(|err| reason_for(&err))?;
   if (200..300).contains(&response.status) {
      Ok(response)
   } else {
      Err(status_reason(response.status))
   }
}

fn parsed(response: &web::Answer) -> Option<Tree> {
   Tree::parse(&String::from_utf8_lossy(&response.body))
}

async fn to_zipline(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.zipline_url.is_empty() || setup.zipline_token.is_empty() {
      return Err("Add your Zipline address and token in the plugin settings first.");
   }
   let response = post(
      format!("{}/api/upload", setup.zipline_url),
      &setup.zipline_token,
      file,
      name,
   )
   .await?;
   let first = parsed(&response)
      .and_then(|reply| reply.at("files"))
      .and_then(|files| files.items().into_iter().next());
   first
      .and_then(|entry| entry.as_text().or_else(|| entry.text("url")))
      .filter(|link| link.starts_with("http"))
      .ok_or("The service answered, but sent no link back.")
}

async fn to_nest(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.nest_token.is_empty() {
      return Err("Add your Nest token in the plugin settings first.");
   }
   let response = post(NEST_UPLOAD.to_owned(), &setup.nest_token, file, name).await?;
   parsed(&response)
      .and_then(|reply| reply.at("fileURL").or_else(|| reply.at("url"))?.as_text())
      .filter(|link| link.starts_with("http"))
      .ok_or("The service answered, but sent no link back.")
}

async fn to_webdav(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.webdav_folder.is_empty() {
      return Err("Add your WebDAV folder in the plugin settings first.");
   }
   let path = coding::percent(name);
   let mut headers = vec![(
      "Content-Type".to_owned(),
      if file.kind.is_empty() {
         "application/octet-stream".to_owned()
      } else {
         file.kind.clone()
      },
   )];
   if !setup.webdav_user.is_empty() {
      let login =
         coding::base64(format!("{}:{}", setup.webdav_user, setup.webdav_password).as_bytes());
      headers.push(("Authorization".to_owned(), format!("Basic {login}")));
   }
   let response = web::fetch(web::Request {
      method: web::Method::Put,
      url: format!("{}/{path}", setup.webdav_folder),
      headers,
      body: Some(file.bytes.clone()),
   })
   .await
   .map_err(|err| reason_for(&err))?;
   if !(200..300).contains(&response.status) {
      return Err(status_reason(response.status));
   }
   let base = if setup.webdav_public.is_empty() {
      &setup.webdav_folder
   } else {
      &setup.webdav_public
   };
   Ok(format!("{base}/{path}"))
}

fn shape() -> Vec<Field> {
   vec![Field::new(Takes::File, "file", "The file to upload").needed()]
}

async fn run_upload(file: PickedFile) -> commands::Answer {
   let setup = setup();
   let name = if setup.random_name {
      random_name(&file.name)
   } else {
      safe_name(&file.name)
   };
   screen::toast("Uploading the file");
   let result = match setup.service {
      Service::Zipline => to_zipline(&setup, &file, &name).await,
      Service::Nest => to_nest(&setup, &file, &name).await,
      Service::WebDav => to_webdav(&setup, &file, &name).await,
   };
   let link = match result {
      Ok(link) => link,
      Err(reason) => {
         app::note(&format!("file-upload: {reason}"));
         screen::toast(&format!("Upload failed. {reason}"));
         return commands::Answer::Nothing;
      },
   };
   if setup.send_now {
      screen::toast("Uploaded, sending the link");
      return commands::Answer::Send(link);
   }
   match screen::write(&link) {
      Ok(()) => screen::toast("Uploaded, the link is in your message box"),
      Err(_) => {
         screen::copy(&link);
         screen::toast("Uploaded, the link was copied");
      },
   }
   commands::Answer::Nothing
}

struct FileUpload;

#[velacord_sdk::plugin(
   options: Options,
   description: "Uploads a file to your own Zipline, Nest or WebDAV storage with /upload and gives you the link",
   warning: "Sends the file you pick with /upload, and the token or password you entered, to the service you chose: your Zipline, nest.rip or your WebDAV storage. Use addresses that start with https, otherwise they travel unprotected",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for FileUpload {
   async fn start() -> Result<(), String> {
      Slash::new(
         "upload",
         "Uploads a file to your own storage and gives you the link",
      )
      .asks(shape())
      .needed(0u32)?;
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let file = invocation.given.into_iter().find_map(|argument| {
         match argument.1 {
            Given::File(file) => Some(file),
            _ => None,
         }
      });
      let Some(file) = file else {
         screen::toast("Pick a file to upload");
         return commands::Answer::Nothing;
      };
      if file.bytes.is_empty() {
         screen::toast("That file is empty");
         return commands::Answer::Nothing;
      }
      if BUSY.replace(true) {
         screen::toast("Still uploading the last file, please wait");
         return commands::Answer::Nothing;
      }
      let outcome = run_upload(file).await;
      BUSY.set(false);
      outcome
   }

   async fn changed(_key: OptionsKey, options: Options) {
      SETUP.set(Some(options.into()));
      screen::toast("Saved");
   }
}
