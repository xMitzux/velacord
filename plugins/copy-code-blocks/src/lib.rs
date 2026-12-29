use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const FENCE: &str = "```";
const MOST_CHOICES: usize = 12;

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

struct Block {
   language: Option<String>,
   code:     String,
}

impl Block {
   fn lines(&self) -> usize {
      self.code.lines().count().max(1)
   }

   fn label(&self, number: usize) -> String {
      let lines = match self.lines() {
         1 => "1 line".to_owned(),
         many => format!("{many} lines"),
      };
      match &self.language {
         Some(language) => format!("Block {number}: {language}, {lines}"),
         None => format!("Block {number}: {lines}"),
      }
   }
}

fn fenced(text: &str) -> Vec<Block> {
   let mut blocks = Vec::new();
   let mut rest = text;
   while let Some(open) = rest.find(FENCE) {
      let after = &rest[open + FENCE.len()..];
      let Some(close) = after.find(FENCE) else {
         break;
      };
      let inner = &after[..close];
      let (first, body) = inner.split_once('\n').unwrap_or(("", inner));
      let first_word = first.trim();
      let looks_like_language = !first_word.is_empty()
         && first_word.len() <= 20
         && first_word.chars().all(|letter| {
            letter.is_ascii_alphanumeric() || matches!(letter, '+' | '#' | '-' | '_' | '.')
         });
      let (language, code) = if inner.contains('\n') && looks_like_language {
         (Some(first_word.to_owned()), body)
      } else if inner.contains('\n') && first_word.is_empty() {
         (None, body)
      } else {
         (None, inner)
      };
      let code = code.trim_end_matches(['\n', '\r']).to_owned();
      if !code.trim().is_empty() {
         blocks.push(Block { language, code });
      }
      rest = &after[close + FENCE.len()..];
   }
   blocks
}

fn inline(text: &str) -> Vec<Block> {
   let mut blocks = Vec::new();
   let mut rest = text;
   while let Some(open) = rest.find('`') {
      let after = &rest[open + 1..];
      let Some(close) = after.find('`') else {
         break;
      };
      let code = &after[..close];
      if !code.trim().is_empty() && !code.contains('\n') {
         blocks.push(Block {
            language: None,
            code:     code.to_owned(),
         });
      }
      rest = &after[close + 1..];
   }
   blocks
}

fn blocks_in(text: &str) -> Vec<Block> {
   let found = fenced(text);
   if found.is_empty() {
      inline(text)
   } else {
      found
   }
}

fn copied(block: &Block) {
   screen::copy(&block.code);
   match block.lines() {
      1 => screen::toast("Code copied"),
      lines => screen::toast(&format!("Code copied ({lines} lines)")),
   }
}

struct CopyCodeBlocks;

#[velacord_sdk::plugin(
   description: "Copies the code from code blocks in a message without the backticks, from the message menu",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CopyCodeBlocks {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Copy code".to_owned(),
            icon:   Some(Icon::Named("AngleBrackets".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| text.contains('`') && !blocks_in(&text).is_empty())
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let blocks = blocks_in(&message.content().unwrap_or_default());
      match blocks.len() {
         0 => screen::toast("This message has no code"),
         1 => copied(&blocks[0]),
         count => {
            let mut rows: Vec<Choice> = blocks
               .iter()
               .take(MOST_CHOICES)
               .enumerate()
               .map(|(index, block)| {
                  Choice {
                     label:  block.label(index + 1),
                     icon:   None,
                     danger: false,
                  }
               })
               .collect();
            rows.push(Choice {
               label:  format!("All {count} blocks"),
               icon:   None,
               danger: false,
            });
            let all = rows.len() - 1;
            let Some(picked) = screen::ask(Some("Copy which code?".to_owned()), None, rows).await
            else {
               return;
            };
            let picked = usize::try_from(picked).unwrap_or(usize::MAX);
            if picked == all {
               let joined = blocks
                  .iter()
                  .map(|block| block.code.as_str())
                  .collect::<Vec<_>>()
                  .join("\n\n");
               screen::copy(&joined);
               screen::toast(&format!("Copied all {count} code blocks"));
            } else if let Some(block) = blocks.get(picked) {
               copied(block);
            }
         },
      }
   }
}
