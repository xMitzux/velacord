use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::get,
   host::now,
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Component,
      Mounted,
      Node,
      ProfileTab,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_profile_tab,
      open_url,
      toast,
   },
};

const TAB: u32 = 0;
const PART: u32 = 1;
const OPEN_PROFILE: u32 = 2;
const RELOAD: u32 = 3;
const FIRST_REPO: u32 = 100;
const SHOWN_REPOS: usize = 8;
const FRESH_MS: u64 = 30 * 60_000;
const REMEMBERED: usize = 200;
const LONGEST_DESCRIPTION: usize = 160;
const RED: u32 = 0xED_4245;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

#[derive(Clone)]
struct Repo {
   name:        String,
   description: Option<String>,
   language:    Option<String>,
   stars:       u64,
   url:         String,
}

#[derive(Clone)]
enum Found {
   NoAccount,
   Account { login: String, repos: Vec<Repo> },
   Problem(&'static str),
}

struct Shown {
   profile:  Option<String>,
   repos:    Vec<String>,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

thread_local! {
   static PROFILE_TAB: RefCell<Option<ProfileTab>> = const { RefCell::new(None) };
   static CACHE: RefCell<HashMap<u64, (Found, u64)>> = RefCell::new(HashMap::new());
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static LAST_USER: RefCell<Option<u64>> = const { RefCell::new(None) };
}

async fn github_account(user: u64) -> Result<Option<(String, Option<String>)>, &'static str> {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = get(path).await.map_err(|err| {
      write(Level::Info, &format!("github-repos: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this profile. Please try again.");
   }
   let profile = Value::parse(&response.body).ok_or("Couldn't read this profile")?;
   let accounts = profile.get("connected_accounts").map(|list| list.items()).unwrap_or_default();
   Ok(accounts.iter().find_map(|account| {
      if account.get("type")?.text()? != "github" {
         return None;
      }
      let name = account.get("name")?.text()?;
      Some((name, account.get("id").and_then(|id| id.text())))
   }))
}

async fn github(path: String) -> Result<(u16, Vec<u8>), &'static str> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     format!("https://api.github.com{path}"),
      headers: vec![
         ("User-Agent".to_owned(), "Velacord".to_owned()),
         ("Accept".to_owned(), "application/vnd.github+json".to_owned()),
      ],
      body:    None,
   })
   .await
   .map_err(|err| {
      write(Level::Info, &format!("github-repos: {err:?}"));
      "Couldn't reach GitHub. Please try again."
   })?;
   Ok((response.status, response.body))
}

fn read_repos(body: &[u8]) -> Option<Vec<Repo>> {
   let list = Value::parse(std::str::from_utf8(body).ok()?)?;
   let mut repos = list
      .items()
      .iter()
      .filter(|repo| repo.get("fork").and_then(|fork| fork.boolean()) != Some(true))
      .filter_map(|repo| {
         Some(Repo {
            name:        repo.get("name")?.text()?,
            description: repo.get("description").and_then(|text| text.text()).filter(|text| !text.trim().is_empty()),
            language:    repo.get("language").and_then(|text| text.text()),
            stars:       repo.get("stargazers_count").and_then(|stars| stars.unsigned()).unwrap_or(0),
            url:         repo.get("html_url")?.text()?,
         })
      })
      .collect::<Vec<_>>();
   repos.sort_by(|left, right| right.stars.cmp(&left.stars).then_with(|| left.name.cmp(&right.name)));
   repos.truncate(SHOWN_REPOS);
   Some(repos)
}

async fn look_up(user: u64) -> Found {
   let (login, id) = match github_account(user).await {
      Ok(Some(account)) => account,
      Ok(None) => return Found::NoAccount,
      Err(problem) => return Found::Problem(problem),
   };
   let mut paths = vec![format!("/users/{login}/repos?per_page=100&type=owner")];
   if let Some(id) = id {
      paths.push(format!("/user/{id}/repos?per_page=100&type=owner"));
   }
   for path in paths {
      match github(path).await {
         Ok((200, body)) => {
            return match read_repos(&body) {
               Some(repos) => Found::Account { login, repos },
               None => Found::Problem("Couldn't read the answer from GitHub"),
            };
         },
         Ok((403 | 429, _)) => return Found::Problem("GitHub is limiting requests right now. Please try again later."),
         Ok(_) => {},
         Err(problem) => return Found::Problem(problem),
      }
   }
   Found::Problem("Couldn't find this GitHub account")
}

async fn cached(user: u64, again: bool) -> Found {
   let known = CACHE.with_borrow(|cache| cache.get(&user).cloned());
   if !again
      && let Some((found, at)) = known
      && now().saturating_sub(at) < FRESH_MS
   {
      return found;
   }
   let found = look_up(user).await;
   if !matches!(found, Found::Problem(_)) {
      CACHE.with_borrow_mut(|cache| {
         if cache.len() >= REMEMBERED {
            cache.clear();
         }
         cache.insert(user, (found.clone(), now()));
      });
   }
   found
}

fn node(tag: u32, component: &Component) -> Result<Node, UiError> {
   Node::create(tag, component)
}

fn text(value: &str, style: TextStyle) -> Result<Node, UiError> {
   node(PART, &Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
}

fn button(tag: u32, label: &str) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   }))
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(PART, &Card {
      title: title.map(str::to_owned),
      accent,
   })
   .or_else(|_| {
      let fallback = node(PART, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.insert(&text(title, TextStyle::Heading)?, None);
      }
      Ok(fallback)
   })
}

fn badge(value: &str, color: u32) -> Result<Node, UiError> {
   Node::create_badge(PART, &Badge {
      text:  value.to_owned(),
      color: Some(color),
   })
   .or_else(|_| text(value, TextStyle::Muted))
}

fn shortened(value: &str) -> String {
   if value.chars().count() <= LONGEST_DESCRIPTION {
      return value.to_owned();
   }
   format!("{}…", value.chars().take(LONGEST_DESCRIPTION).collect::<String>())
}

fn stars(repo: &Repo) -> String {
   if repo.stars == 1 { "1 star".to_owned() } else { format!("{} stars", repo.stars) }
}

fn render(user: u64, found: &Found) -> Result<(), UiError> {
   let root = node(PART, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   let mut nodes = Vec::new();
   let mut profile = None;
   let mut links = Vec::new();
   let add = |part: Node, nodes: &mut Vec<Node>| {
      root.insert(&part, None);
      nodes.push(part);
   };
   match found {
      Found::NoAccount => {
         let empty = card(None, None)?;
         let line = text("No GitHub account is linked to this profile.", TextStyle::Muted)?;
         empty.insert(&line, None);
         nodes.push(line);
         add(empty, &mut nodes);
      },
      Found::Problem(problem) => {
         let trouble = card(None, Some(RED))?;
         let line = text(problem, TextStyle::Muted)?;
         let again = button(RELOAD, "Try again")?;
         trouble.insert(&line, None);
         trouble.insert(&again, None);
         nodes.extend([line, again]);
         add(trouble, &mut nodes);
      },
      Found::Account { login, repos } => {
         if repos.is_empty() {
            let empty = card(None, None)?;
            let line = text(&format!("{login} has no public repositories of their own."), TextStyle::Muted)?;
            empty.insert(&line, None);
            nodes.push(line);
            add(empty, &mut nodes);
         }
         for (index, repo) in repos.iter().enumerate() {
            let holder = card(Some(&repo.name), None)?;
            let mut parts = Vec::new();
            if let Some(description) = &repo.description {
               parts.push(text(&shortened(description), TextStyle::Body)?);
            }
            let facts = node(PART, &Component::Row(Stack {
               gap:   Space::Xs,
               align: Align::Center,
               wrap:  true,
            }))?;
            let mut chips = vec![badge(&stars(repo), GOLD)?];
            if let Some(language) = &repo.language {
               chips.push(badge(language, BLUE)?);
            }
            for chip in &chips {
               facts.insert(chip, None);
            }
            nodes.extend(chips);
            parts.push(facts);
            let tag = FIRST_REPO + u32::try_from(index).unwrap_or(0);
            parts.push(button(tag, &format!("Open {} on GitHub", repo.name))?);
            for part in &parts {
               holder.insert(part, None);
            }
            nodes.extend(parts);
            add(holder, &mut nodes);
            links.push(repo.url.clone());
         }
         let url = format!("https://github.com/{login}");
         let footer = node(PART, &Component::Row(stack(Space::Sm, Align::Center)))?;
         let open = button(OPEN_PROFILE, &format!("Open {login}'s GitHub profile"))?;
         footer.insert(&open, None);
         nodes.push(open);
         add(footer, &mut nodes);
         profile = Some(url);
      },
   }
   let mounted = PROFILE_TAB
      .with_borrow(|tab| tab.as_ref().map(|tab| tab.show(user, &root)))
      .ok_or(UiError::Failed)??;
   nodes.push(root);
   SHOWN.set(Some(Shown {
      profile,
      repos: links,
      _nodes: nodes,
      _mounted: mounted,
   }));
   Ok(())
}

async fn open_for(user: u64, again: bool) {
   LAST_USER.set(Some(user));
   let found = cached(user, again).await;
   if let Err(err) = render(user, &found) {
      write(Level::Warn, &format!("github-repos: {}", err.name()));
      toast("Couldn't show the GitHub tab");
   }
}

fn open_link(url: Option<String>, what: &str) {
   let Some(url) = url else {
      return;
   };
   match open_url(&url) {
      Ok(()) => toast(&format!("Opening {what} on GitHub")),
      Err(_) => toast("Couldn't open the link"),
   }
}

struct GithubRepos;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.22.0400",
   grants: [discord_read, http],
   description: "Shows the public repositories of a linked GitHub account. On a computer, right-click a message and pick GitHub. On a phone, open the GitHub tab on a profile",
   warning: "Sends the GitHub name or ID linked on someone's profile to api.github.com when you open GitHub for that person",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GithubRepos {
   async fn init() -> Result<(), String> {
      let tab = add_profile_tab(TAB, "GitHub", 0).map_err(|err| err.name().to_owned())?;
      if let Err(err) = tab.set_icon(&Icon::Mana("AngleBrackets".to_owned())) {
         write(Level::Info, &format!("github-repos: no icon for the GitHub row: {}", err.name()));
      }
      PROFILE_TAB.set(Some(tab));
      Ok(())
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (_, Event::Opened(user)) => open_for(user, false).await,
         (RELOAD, Event::Press) => {
            if let Some(user) = LAST_USER.with_borrow(|user| *user) {
               toast("Loading again");
               open_for(user, true).await;
            }
         },
         (OPEN_PROFILE, Event::Press) => {
            let url = SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| shown.profile.clone()));
            open_link(url, "their profile");
         },
         (tag, Event::Press) if tag >= FIRST_REPO => {
            let index = usize::try_from(tag - FIRST_REPO).unwrap_or(usize::MAX);
            let url = SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| shown.repos.get(index).cloned()));
            open_link(url, "the repository");
         },
         _ => {},
      }
   }
}
