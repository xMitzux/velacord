use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   app,
   rest,
   screen::{
      self,
      Tab,
   },
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Part,
      Stack,
      Touch,
      Words,
   },
   web,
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
   _mounted: screen::Shown,
}

thread_local! {
   static PROFILE_TAB: RefCell<Option<Tab>> = const { RefCell::new(None) };
   static CACHE: RefCell<HashMap<u64, (Found, u64)>> = RefCell::new(HashMap::new());
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static LAST_USER: RefCell<Option<u64>> = const { RefCell::new(None) };
}

async fn github_account(user: u64) -> Result<Option<(String, Option<String>)>, &'static str> {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = rest::get(path).await.map_err(|err| {
      app::note(&format!("github-repos: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this profile. Please try again.");
   }
   let profile = response.body.tree().ok_or("Couldn't read this profile")?;
   let accounts = profile.list("connected_accounts");
   Ok(accounts.iter().find_map(|account| {
      if account.text("type")? != "github" {
         return None;
      }
      let name = account.text("name")?;
      Some((name, account.text("id")))
   }))
}

async fn github(path: String) -> Result<(u16, Vec<u8>), &'static str> {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     format!("https://api.github.com{path}"),
      headers: vec![
         ("User-Agent".to_owned(), "Velacord".to_owned()),
         (
            "Accept".to_owned(),
            "application/vnd.github+json".to_owned(),
         ),
      ],
      body:    None,
   })
   .await
   .map_err(|err| {
      app::note(&format!("github-repos: {err:?}"));
      "Couldn't reach GitHub. Please try again."
   })?;
   Ok((response.status, response.body))
}

fn read_repos(body: &[u8]) -> Option<Vec<Repo>> {
   let list = Tree::parse(std::str::from_utf8(body).ok()?)?;
   let mut repos = list
      .items()
      .iter()
      .filter(|repo| repo.truth("fork") != Some(true))
      .filter_map(|repo| {
         Some(Repo {
            name:        repo.text("name")?,
            description: repo
               .text("description")
               .filter(|text| !text.trim().is_empty()),
            language:    repo.text("language"),
            stars:       repo.id("stargazers_count").unwrap_or(0),
            url:         repo.text("html_url")?,
         })
      })
      .collect::<Vec<_>>();
   repos.sort_by(|left, right| {
      right
         .stars
         .cmp(&left.stars)
         .then_with(|| left.name.cmp(&right.name))
   });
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
         Ok((403 | 429, _)) => {
            return Found::Problem(
               "GitHub is limiting requests right now. Please try again later.",
            );
         },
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
      && app::clock().saturating_sub(at) < FRESH_MS
   {
      return found;
   }
   let found = look_up(user).await;
   if !matches!(found, Found::Problem(_)) {
      CACHE.with_borrow_mut(|cache| {
         if cache.len() >= REMEMBERED {
            cache.clear();
         }
         cache.insert(user, (found.clone(), app::clock()));
      });
   }
   found
}

fn node(tag: u32, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag, component)
}

fn text(value: &str, style: Lettering) -> Result<Node, Trouble> {
   node(
      PART,
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
}

fn button(tag: u32, label: &str) -> Result<Node, Trouble> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     ButtonLook::Second,
         active:   false,
         disabled: false,
      }),
   )
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wraps: false,
   }
}

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      PART,
      &Part::Card(Card {
         title: title.map(str::to_owned),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = node(PART, &Part::Column(stack(Gap::Small, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.put(&text(title, Lettering::Title)?, None);
      }
      Ok(fallback)
   })
}

fn badge(value: &str, color: u32) -> Result<Node, Trouble> {
   Node::new(
      PART,
      &Part::Badge(Badge {
         text:  value.to_owned(),
         color: Some(color),
      }),
   )
   .or_else(|_| text(value, Lettering::Quiet))
}

fn shortened(value: &str) -> String {
   if value.chars().count() <= LONGEST_DESCRIPTION {
      return value.to_owned();
   }
   format!(
      "{}…",
      value.chars().take(LONGEST_DESCRIPTION).collect::<String>()
   )
}

fn stars(repo: &Repo) -> String {
   if repo.stars == 1 {
      "1 star".to_owned()
   } else {
      format!("{} stars", repo.stars)
   }
}

fn render(user: u64, found: &Found) -> Result<(), Trouble> {
   let root = node(PART, &Part::Column(stack(Gap::Medium, Align::Stretch)))?;
   let mut nodes = Vec::new();
   let mut profile = None;
   let mut links = Vec::new();
   let add = |part: Node, nodes: &mut Vec<Node>| {
      root.put(&part, None);
      nodes.push(part);
   };
   match found {
      Found::NoAccount => {
         let empty = card(None, None)?;
         let line = text(
            "No GitHub account is linked to this profile.",
            Lettering::Quiet,
         )?;
         empty.put(&line, None);
         nodes.push(line);
         add(empty, &mut nodes);
      },
      Found::Problem(problem) => {
         let trouble = card(None, Some(RED))?;
         let line = text(problem, Lettering::Quiet)?;
         let again = button(RELOAD, "Try again")?;
         trouble.put(&line, None);
         trouble.put(&again, None);
         nodes.extend([line, again]);
         add(trouble, &mut nodes);
      },
      Found::Account { login, repos } => {
         if repos.is_empty() {
            let empty = card(None, None)?;
            let line = text(
               &format!("{login} has no public repositories of their own."),
               Lettering::Quiet,
            )?;
            empty.put(&line, None);
            nodes.push(line);
            add(empty, &mut nodes);
         }
         for (index, repo) in repos.iter().enumerate() {
            let holder = card(Some(&repo.name), None)?;
            let mut parts = Vec::new();
            if let Some(description) = &repo.description {
               parts.push(text(&shortened(description), Lettering::Normal)?);
            }
            let facts = node(
               PART,
               &Part::Row(Stack {
                  gap:   Gap::Tiny,
                  align: Align::Middle,
                  wraps: true,
               }),
            )?;
            let mut chips = vec![badge(&stars(repo), GOLD)?];
            if let Some(language) = &repo.language {
               chips.push(badge(language, BLUE)?);
            }
            for chip in &chips {
               facts.put(chip, None);
            }
            nodes.extend(chips);
            parts.push(facts);
            let tag = FIRST_REPO + u32::try_from(index).unwrap_or(0);
            parts.push(button(tag, &format!("Open {} on GitHub", repo.name))?);
            for part in &parts {
               holder.put(part, None);
            }
            nodes.extend(parts);
            add(holder, &mut nodes);
            links.push(repo.url.clone());
         }
         let url = format!("https://github.com/{login}");
         let footer = node(PART, &Part::Row(stack(Gap::Small, Align::Middle)))?;
         let open = button(OPEN_PROFILE, &format!("Open {login}'s GitHub profile"))?;
         footer.put(&open, None);
         nodes.push(open);
         add(footer, &mut nodes);
         profile = Some(url);
      },
   }
   let mounted = PROFILE_TAB
      .with_borrow(|tab| tab.as_ref().map(|tab| tab.show(user, &root)))
      .ok_or(Trouble::Failed)??;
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
      app::warn(&format!("github-repos: {}", err.name()));
      screen::toast("Couldn't show the GitHub tab");
   }
}

fn open_link(url: Option<String>, what: &str) {
   let Some(url) = url else {
      return;
   };
   match screen::open_link(&url) {
      Ok(()) => screen::toast(&format!("Opening {what} on GitHub")),
      Err(_) => screen::toast("Couldn't open the link"),
   }
}

struct GithubRepos;

#[velacord_sdk::plugin(
   description: "Shows the public repositories of a linked GitHub account. On a computer, right-click a message and pick GitHub. On a phone, open the GitHub tab on a profile",
   warning: "Sends the GitHub name or ID linked on someone's profile to api.github.com when you open GitHub for that person",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GithubRepos {
   async fn start() -> Result<(), String> {
      let tab = screen::add_tab(TAB, "GitHub", 0).map_err(|err| err.name().to_owned())?;
      if let Err(err) = tab.icon(&Icon::Named("AngleBrackets".to_owned())) {
         app::note(&format!(
            "github-repos: no icon for the GitHub row: {}",
            err.name()
         ));
      }
      PROFILE_TAB.set(Some(tab));
      Ok(())
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (_, Touch::Opened(user)) => open_for(user, false).await,
         (RELOAD, Touch::Pressed) => {
            if let Some(user) = LAST_USER.with_borrow(|user| *user) {
               screen::toast("Loading again");
               open_for(user, true).await;
            }
         },
         (OPEN_PROFILE, Touch::Pressed) => {
            let url =
               SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| shown.profile.clone()));
            open_link(url, "their profile");
         },
         (tag, Touch::Pressed) if tag >= FIRST_REPO => {
            let index = usize::try_from(tag - FIRST_REPO).unwrap_or(usize::MAX);
            let url = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()
                  .and_then(|shown| shown.repos.get(index).cloned())
            });
            open_link(url, "the repository");
         },
         _ => {},
      }
   }
}
