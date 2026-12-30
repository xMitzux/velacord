import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const OLDEST = "Update 41";
const MOST = 5;

const plain = (text) => text.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/\*\*([^*]+)\*\*/g, "$1").replace(/`([^`]+)`/g, "$1").trim();

export const changesFrom = (changelog) => {
   const all = [];
   for (const line of changelog.split(/\r?\n/)) {
      const now = all.at(-1);
      const part = now?.parts.at(-1);
      const name = line.match(/^## (?:Beta, )?(.+)$/)?.[1];
      const title = line.match(/^### (.+)$/)?.[1];
      const text = plain(line.replace(/^\s*- /, ""));
      if (name) {
         if (all.length === MOST || now?.name === OLDEST) break;
         all.push({ name: plain(name), about: "", parts: [] });
      } else if (!now || !text) continue;
      else if (title) now.parts.push({ title: plain(title), lines: [] });
      else if (part) part.lines.push(text);
      else now.about = now.about ? `${now.about}\n${text}` : text;
   }
   const empty = all.find((entry) => !entry.about && !entry.parts.length) ?? all.flatMap((entry) => entry.parts).find((part) => !part.lines.length);
   if (!all.length || empty) throw new Error(`CHANGELOG.md has an empty place: ${empty?.name ?? empty?.title ?? "no update at all"}`);
   return all;
};

const own = fileURLToPath(import.meta.url);
if (process.argv[1] && resolve(process.argv[1]) === own) console.log(JSON.stringify(changesFrom(readFileSync(join(dirname(own), "..", "CHANGELOG.md"), "utf8")), null, 2));
