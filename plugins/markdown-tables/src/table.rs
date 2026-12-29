use crate::Look;

const FENCE: &str = "```";

pub type Pair = (String, String);

pub struct Drawn {
   pub text:  String,
   pub pairs: Vec<Pair>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
   Left,
   Center,
   Right,
}

fn cells(line: &str) -> Vec<String> {
   let trimmed = line.trim();
   let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
   let inner = inner.strip_suffix('|').unwrap_or(inner);
   let mut found = Vec::new();
   let mut current = String::new();
   let mut escaped = false;
   for letter in inner.chars() {
      if escaped {
         current.push(letter);
         escaped = false;
      } else if letter == '\\' {
         escaped = true;
      } else if letter == '|' {
         found.push(current.trim().to_owned());
         current.clear();
      } else {
         current.push(letter);
      }
   }
   found.push(current.trim().to_owned());
   found
}

fn alignments(line: &str) -> Option<Vec<Align>> {
   if !line.contains('|') && !line.trim_start().starts_with('-') {
      return None;
   }
   let parts = cells(line);
   if parts.is_empty() {
      return None;
   }
   parts
      .iter()
      .map(|part| {
         let dashes = part.trim_matches(':');
         if dashes.len() < 3 || !dashes.chars().all(|letter| letter == '-') {
            return None;
         }
         Some(match (part.starts_with(':'), part.ends_with(':')) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
         })
      })
      .collect()
}

fn width(text: &str) -> usize {
   text.chars().count()
}

fn pad(text: &str, size: usize, align: Align) -> String {
   let gap = size.saturating_sub(width(text));
   let (before, after) = match align {
      Align::Left => (0, gap),
      Align::Right => (gap, 0),
      Align::Center => (gap / 2, gap - gap / 2),
   };
   format!("{}{text}{}", " ".repeat(before), " ".repeat(after))
}

fn draw(header: &[String], aligns: &[Align], rows: &[Vec<String>], look: Look) -> Vec<String> {
   let columns = aligns.len();
   let fit = |row: &[String]| {
      (0..columns)
         .map(|column| {
            row.get(column)
               .cloned()
               .unwrap_or_default()
               .replace('`', "'")
         })
         .collect::<Vec<_>>()
   };
   let header = fit(header);
   let rows = rows.iter().map(|row| fit(row)).collect::<Vec<_>>();
   let sizes = (0..columns)
      .map(|column| {
         rows
            .iter()
            .map(|row| width(&row[column]))
            .chain([width(&header[column])])
            .max()
            .unwrap_or(0)
            .max(1)
      })
      .collect::<Vec<_>>();
   let (bar, rule, cross) = match look {
      Look::Lines => ("│", "─", "┼"),
      Look::Plain => ("|", "-", "+"),
   };
   let line = |row: &[String]| {
      row.iter()
         .enumerate()
         .map(|(column, text)| pad(text, sizes[column], aligns[column]))
         .collect::<Vec<_>>()
         .join(&format!(" {bar} "))
   };
   let divider = sizes
      .iter()
      .map(|size| rule.repeat(*size))
      .collect::<Vec<_>>()
      .join(&format!("{rule}{cross}{rule}"));
   let mut out = vec![line(&header), divider];
   out.extend(rows.iter().map(|row| line(row)));
   out
}

pub fn render_tables(content: &str, look: Look) -> Option<Drawn> {
   if !content.contains('|') || !content.contains("---") {
      return None;
   }
   let lines = content.lines().collect::<Vec<_>>();
   let mut out = Vec::with_capacity(lines.len());
   let mut pairs = Vec::new();
   let mut in_code = false;
   let mut at = 0;
   while at < lines.len() {
      let current = lines[at];
      if current.trim_start().starts_with(FENCE) {
         in_code = !in_code;
         out.push(current.to_owned());
         at += 1;
         continue;
      }
      let table = (!in_code && current.contains('|'))
         .then(|| lines.get(at + 1).and_then(|next| alignments(next)))
         .flatten()
         .filter(|aligns| cells(current).len() == aligns.len() && aligns.len() >= 2);
      let Some(aligns) = table else {
         out.push(current.to_owned());
         at += 1;
         continue;
      };
      let header = cells(current);
      let mut rows = Vec::new();
      let mut next = at + 2;
      while let Some(row) = lines
         .get(next)
         .filter(|row| row.contains('|') && !row.trim().is_empty())
      {
         rows.push(cells(row));
         next += 1;
      }
      let drawn = draw(&header, &aligns, &rows, look);
      out.push(FENCE.to_owned());
      out.extend(drawn.iter().cloned());
      out.push(FENCE.to_owned());
      pairs.extend(
         drawn
            .into_iter()
            .zip(lines[at..next].iter().map(|line| (*line).to_owned())),
      );
      at = next;
   }
   (!pairs.is_empty()).then(|| {
      Drawn {
         text: out.join("\n"),
         pairs,
      }
   })
}

fn is_rule(line: &str) -> bool {
   let line = line.trim();
   line.contains(['─', '-']) && line.chars().all(|letter| "─┼-+|: ".contains(letter))
}

fn drawn_cells(line: &str) -> Vec<String> {
   let bar = if line.contains('│') { '│' } else { '|' };
   line.split(bar).map(|cell| cell.trim().to_owned()).collect()
}

fn table_row(cells: &[String]) -> String {
   let escaped = cells
      .iter()
      .map(|cell| cell.replace('|', "\\|"))
      .collect::<Vec<_>>();
   format!("| {} |", escaped.join(" | "))
}

fn looks_drawn(block: &[&str]) -> bool {
   let Some(divider) = block.get(1) else {
      return false;
   };
   let (rule, cross, bar) = if divider.contains('┼') {
      ('─', '┼', '│')
   } else {
      ('-', '+', '|')
   };
   let parts = divider.split(cross).collect::<Vec<_>>();
   if parts.len() < 2
      || !parts
         .iter()
         .all(|part| part.chars().all(|letter| letter == rule))
   {
      return false;
   }
   let last = parts.len() - 1;
   let mut widest = vec![0; parts.len()];
   for (at, row) in block.iter().enumerate() {
      if at == 1 {
         continue;
      }
      let cells = row.split(bar).collect::<Vec<_>>();
      if cells.len() != parts.len() {
         return false;
      }
      for (column, cell) in cells.iter().enumerate() {
         if column != last && width(cell) != width(parts[column]) {
            return false;
         }
         widest[column] = widest[column].max(width(cell.trim()));
      }
   }
   parts.iter().enumerate().all(|(column, part)| {
      let margins = if column == 0 || column == last { 1 } else { 2 };
      width(part) == widest[column].max(1) + margins
   })
}

fn source_of(block: &[&str], known: Option<&[Pair]>) -> Option<Vec<String>> {
   let find = |line: &str| {
      known?
         .iter()
         .find(|(drawn, _)| drawn.trim_end() == line.trim_end())
         .map(|(_, source)| source.clone())
   };
   let ours = if known.is_some() {
      block.iter().any(|line| find(line).is_some())
   } else {
      looks_drawn(block)
   };
   if !ours {
      return None;
   }
   let mut rows = block
      .iter()
      .filter(|line| !line.trim().is_empty() && !is_rule(line));
   let header = rows.next()?;
   let columns = drawn_cells(header).len();
   let divider = block
      .iter()
      .filter(|line| is_rule(line))
      .find_map(|line| find(line))
      .filter(|source| alignments(source).is_some_and(|aligns| aligns.len() == columns))
      .unwrap_or_else(|| table_row(&vec!["---".to_owned(); columns]));
   let source = |line: &str| find(line).unwrap_or_else(|| table_row(&drawn_cells(line)));
   let mut out = vec![source(header), divider];
   out.extend(rows.map(|row| source(row)));
   Some(out)
}

pub fn undraw(content: &str, known: Option<&[Pair]>) -> Option<String> {
   let lines = content.lines().collect::<Vec<_>>();
   let mut out = Vec::with_capacity(lines.len());
   let mut changed = false;
   let mut at = 0;
   while at < lines.len() {
      let opened = lines[at]
         .split_once(FENCE)
         .filter(|(_, after)| !after.contains(FENCE));
      let Some((before, language)) = opened else {
         out.push(lines[at].to_owned());
         at += 1;
         continue;
      };
      let closed = (at + 1..lines.len()).find_map(|end| Some((end, lines[end].split_once(FENCE)?)));
      let Some((end, (inside, after))) = closed else {
         out.extend(lines[at..].iter().map(|line| (*line).to_owned()));
         break;
      };
      let source = (language.trim().is_empty() && inside.trim().is_empty())
         .then(|| source_of(&lines[at + 1..end], known))
         .flatten();
      if let Some(source) = source {
         if !before.trim().is_empty() {
            out.push(before.trim_end().to_owned());
         }
         out.extend(source);
         if !after.trim().is_empty() {
            out.push(after.trim().to_owned());
         }
         changed = true;
      } else {
         out.extend(lines[at..=end].iter().map(|line| (*line).to_owned()));
      }
      at = end + 1;
   }
   changed.then(|| out.join("\n"))
}
