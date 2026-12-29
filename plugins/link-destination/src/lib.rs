mod links;

use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
   web::{
      self,
      WebTrouble,
   },
};

const MOST_HOPS: usize = 8;
const MOST_LINKS: usize = 4;
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

enum End {
   Arrived,
   Logger,
   TooMany,
   Failed(String),
}

struct Trace {
   hops: Vec<String>,
   end:  End,
}

fn header(headers: &[(String, String)], name: &str) -> Option<String> {
   headers
      .iter()
      .find(|(key, _)| key.eq_ignore_ascii_case(name))
      .map(|(_, value)| value.clone())
}

async fn step(url: &str, method: web::Method) -> Result<(u16, Option<String>), WebTrouble> {
   let response = web::fetch(web::Request {
      method,
      url: url.to_owned(),
      headers: vec![
         ("User-Agent".to_owned(), AGENT.to_owned()),
         ("x-velacord-no-redirect".to_owned(), "1".to_owned()),
      ],
      body: None,
   })
   .await?;
   Ok((response.status, header(&response.headers, "location")))
}

async fn follow(start: &str) -> Trace {
   let mut hops = vec![start.to_owned()];
   let mut url = start.to_owned();
   for _ in 0..MOST_HOPS {
      if links::under_any(&links::host_of(&url), links::GRABBERS) {
         return Trace {
            hops,
            end: End::Logger,
         };
      }
      let mut answer = step(&url, web::Method::Head).await;
      if matches!(
         answer,
         Ok((400 | 403 | 405 | 501, _)) | Err(WebTrouble::Broken(_))
      ) {
         answer = step(&url, web::Method::Get).await;
      }
      match answer {
         Ok((status, Some(location))) if (300..400).contains(&status) => {
            url = links::resolve(&url, &location);
            hops.push(url.clone());
         },
         Ok(_) => {
            return Trace {
               hops,
               end: End::Arrived,
            };
         },
         Err(WebTrouble::TooBig) => {
            return Trace {
               hops,
               end: End::Arrived,
            };
         },
         Err(WebTrouble::TooSlow) => {
            return Trace {
               hops,
               end: End::Failed("the site took too long to answer".to_owned()),
            };
         },
         Err(WebTrouble::BadUrl) => {
            return Trace {
               hops,
               end: End::Failed("the link can't be checked".to_owned()),
            };
         },
         Err(WebTrouble::Broken(detail)) => {
            app::note(&format!("link-destination: {detail}"));
            return Trace {
               hops,
               end: End::Failed("the site couldn't be reached".to_owned()),
            };
         },
      }
   }
   Trace {
      hops,
      end: End::TooMany,
   }
}

fn short(url: &str) -> String {
   if url.chars().count() <= 90 {
      return url.to_owned();
   }
   format!("{}\u{2026}", url.chars().take(89).collect::<String>())
}

fn describe(trace: &Trace) -> String {
   let first = trace.hops.first().cloned().unwrap_or_default();
   let last = trace.hops.last().cloned().unwrap_or_default();
   let mut lines = vec![short(&first)];
   let jumps = trace.hops.len().saturating_sub(1);
   match &trace.end {
      End::Logger => {
         lines.push(format!(
            "Stopped at {}: this is an IP logger, so it was not contacted",
            links::host_of(&last)
         ))
      },
      End::TooMany => {
         lines.push(format!(
            "Still redirecting after {MOST_HOPS} steps, last seen {}",
            short(&last)
         ))
      },
      End::Failed(why) => {
         if jumps > 0 {
            lines.push(format!(
               "After {jumps} redirects it reaches {}, then {why}",
               short(&last)
            ));
         } else {
            lines.push(format!("Couldn't follow it: {why}"));
         }
      },
      End::Arrived if jumps == 0 => lines.push("Opens this page directly, no redirects".to_owned()),
      End::Arrived => {
         let plural = if jumps == 1 { "redirect" } else { "redirects" };
         lines.push(format!("Ends at {} after {jumps} {plural}", short(&last)));
      },
   }
   let host = links::host_of(&last);
   if links::host_of(&first) != host {
      if let Some(brand) = links::imitates(&host) {
         lines.push(format!("Warning: {host} pretends to be {brand}"));
      } else if links::under_any(&host, links::GRABBERS) {
         lines.push(format!("Warning: {host} logs your IP address"));
      }
   }
   lines.join("\n")
}

fn wanted(message: &Message) -> Vec<String> {
   let mut seen = Vec::new();
   for link in links::links_in(&message.content().unwrap_or_default()) {
      if !seen.contains(&link.url) {
         seen.push(link.url);
      }
   }
   seen.truncate(MOST_LINKS);
   seen
}

fn option(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

struct LinkDestination;

#[velacord_sdk::plugin(
   description: "Adds a Where does this lead message action that follows short links and redirects step by step and shows the final site without opening it",
   version: "1.0.3",
   author: "Velacord",
   warning: "After you press Check the links, contacts every site the links lead through. Those sites see your IP address. It stops before known IP loggers, but it can't know all of them",
   enabled: false,
)]
impl Plugin for LinkDestination {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Where does this lead?".to_owned(),
            icon:   Some(Icon::Named("Link".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !wanted(message).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let urls = wanted(message);
      if urls.is_empty() {
         screen::toast("There is no link in this message");
         return;
      }
      let asked = screen::ask(
         Some("Check where these links lead?".to_owned()),
         Some(
            "Velacord asks each site in the chain where it sends you, without showing you the page. Those sites see \
             your IP address like on a normal visit. It stops before known IP loggers, but it \
             can't know all of them."
               .to_owned(),
         ),
         vec![option("Check the links"), option("Cancel")],
      )
      .await;
      if asked != Some(0) {
         return;
      }
      screen::toast("Following the links\u{2026}");
      let mut parts = Vec::new();
      let mut finals = Vec::new();
      for url in &urls {
         let trace = follow(url).await;
         parts.push(describe(&trace));
         if let Some(last) = trace.hops.last() {
            finals.push(last.clone());
         }
      }
      let picked = screen::ask(
         Some("Where the links lead".to_owned()),
         Some(parts.join("\n\n")),
         vec![option("Copy the final links"), option("Done")],
      )
      .await;
      if picked == Some(0) {
         screen::copy(&finals.join("\n"));
         screen::toast("Copied");
      }
   }
}
