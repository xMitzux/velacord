const SHORT_NAME: usize = 15;

fn stem(name: &str) -> String {
   let name = name.trim().to_lowercase();
   name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

fn base(path: &str) -> &str {
   path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn process_names(comm: &str, exe: Option<&str>, cmdline: &[u8]) -> Vec<String> {
   let args = cmdline
      .split(|&byte| byte == 0)
      .map(String::from_utf8_lossy)
      .filter(|arg| !arg.is_empty())
      .collect::<Vec<_>>();
   let first = args.first().map(|arg| stem(base(arg)));
   let comm = comm.trim_end_matches('\n');
   let mut names = Vec::new();
   if let Some(exe) = exe {
      names.push(stem(base(exe.strip_suffix(" (deleted)").unwrap_or(exe))));
   }
   let wine = first
      .iter()
      .chain(&names)
      .any(|name| name.starts_with("wine"));
   if wine {
      names.extend(
         args
            .iter()
            .skip(1)
            .find(|arg| arg.to_lowercase().ends_with(".exe"))
            .map(|arg| stem(base(arg))),
      );
   }
   names.extend(first);
   if comm.len() < SHORT_NAME || names.is_empty() {
      names.push(stem(comm));
   }
   names.retain(|name| !name.is_empty());
   names.sort_unstable();
   names.dedup();
   names
}

pub fn wanted_by(name: &str, running: &[String]) -> bool {
   let stem = stem(name);
   if stem.is_empty() {
      return false;
   }
   let plain = name
      .trim()
      .to_lowercase()
      .ends_with(".exe")
      .then(|| stem.strip_suffix("64").or_else(|| stem.strip_suffix("32")))
      .flatten()
      .filter(|plain| plain.len() >= 3);
   running
      .iter()
      .any(|running| *running == stem || plain == Some(running.as_str()))
}

fn kilobytes(text: &str, field: &str) -> Option<u64> {
   text
      .lines()
      .find_map(|line| line.strip_prefix(field)?.strip_prefix(':'))?
      .split_whitespace()
      .next()?
      .parse()
      .ok()
}

pub fn private_kb(rollup: &str) -> Option<u64> {
   Some(kilobytes(rollup, "Private_Clean")? + kilobytes(rollup, "Private_Dirty")?)
}

pub fn resident_kb(status: &str) -> Option<u64> {
   kilobytes(status, "RssAnon").or_else(|| kilobytes(status, "VmRSS"))
}

pub fn parent_of(stat: &str) -> Option<u32> {
   stat
      .rsplit_once(')')?
      .1
      .split_whitespace()
      .nth(1)?
      .parse()
      .ok()
}

pub fn idle_answer(answer: &str) -> Option<u64> {
   answer
      .trim()
      .strip_prefix("(uint64 ")?
      .strip_suffix(",)")?
      .parse()
      .ok()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn names(comm: &str, exe: Option<&str>, args: &[&str]) -> Vec<String> {
      process_names(comm, exe, args.join("\0").as_bytes())
   }

   #[test]
   fn native_programs_match_their_windows_names() {
      let obs = names("obs\n", Some("/usr/bin/obs"), &["obs", "--minimize-to-tray"]);
      assert!(wanted_by("obs64.exe", &obs));
      assert!(wanted_by("OBS.exe", &obs));
      assert!(wanted_by("obs", &obs));
      assert!(!wanted_by("obsidian.exe", &obs));
      assert!(!wanted_by("", &obs));
   }

   #[test]
   fn wine_games_are_found_in_the_command_line() {
      let game = names(
         "FiveM_b3258_GTA",
         Some("/usr/lib/wine/wine64-preloader"),
         &[r"C:\Games\FiveM\FiveM_b3258_GTAProcess.exe", "-x"],
      );
      assert!(wanted_by("fivem_b3258_gtaprocess.exe", &game));
      let started = names("wine64", None, &["/usr/bin/wine64", "/home/me/My Games/Foo.EXE"]);
      assert!(wanted_by("foo.exe", &started));
   }

   #[test]
   fn a_file_passed_to_another_program_is_not_running() {
      let editor = names("vim", Some("/usr/bin/vim"), &["vim", "/tmp/foo.exe"]);
      assert!(!wanted_by("foo.exe", &editor));
   }

   #[test]
   fn updated_programs_and_cut_names_still_match() {
      let gone = names("rustdesk", Some("/usr/bin/rustdesk (deleted)"), &[]);
      assert!(wanted_by("rustdesk.exe", &gone));
      assert_eq!(names("averylongprogra", Some("/opt/averylongprogram"), &[]), [
         "averylongprogram"
      ]);
   }

   #[test]
   fn reads_memory_parents_and_idle_time() {
      let rollup = "55-7f ---p 00000000 00:00 0 [rollup]\nRss: 900 kB\nPrivate_Clean:      12 kB\nPrivate_Dirty:     300 kB\n";
      assert_eq!(private_kb(rollup), Some(312));
      assert_eq!(private_kb("Rss: 1 kB"), None);
      assert_eq!(resident_kb("VmRSS:\t 50 kB\nRssAnon:\t 40 kB\n"), Some(40));
      assert_eq!(parent_of("42 (a) b) S 7 42 42 0"), Some(7));
      assert_eq!(idle_answer("(uint64 1234,)\n"), Some(1234));
      assert_eq!(idle_answer("Error: nope"), None);
   }
}
