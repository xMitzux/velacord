import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const usage = `node scripts/ship-places.mjs <locators.json> <target> <Discord version>

Takes the places Velacord found in a running Discord and writes them to
crates/runtime-desktop/located/<target>.json. That file ships with Velacord, so
nobody has to search the same Discord version again after an update.`;

const fail = (message) => {
   console.error(message);
   process.exit(1);
};
const [from, target, discord] = process.argv.slice(2);
if (!from || !target || !/^\d+\.\d+\.\d+$/.test(discord ?? "")) fail(usage);

const BASES = { "windows-x86_64": 0x1_4000_0000n, "linux-x86_64": 0x1_4000_0000n };
const base = BASES[target];
if (!base) fail(`no place list for ${target}`);

const saved = JSON.parse(readFileSync(from, "utf8"), (_, value, context) => {
   if (typeof value !== "number") return value;
   return /^-?\d+$/.test(context.source) ? BigInt(context.source) : JSON.rawJSON(context.source);
});
const parts = saved.key.split(":");
if (parts.length !== 4) fail(`${from} has a key this script doesn't know: ${saved.key}`);

const move = (value) => {
   if (typeof value === "bigint") return JSON.rawJSON(String(value >= saved.base && value < saved.end ? value - saved.base + base : value));
   if (JSON.isRawJSON(value)) return value;
   if (Array.isArray(value)) return value.map(move);
   if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([name, inner]) => [name, move(inner)]));
   return value;
};

const names = Object.keys(saved.results).sort();
if (names.length < 100) fail(`only ${names.length} places in ${from}`);
const lines = names.map((name) => `      ${JSON.stringify(name)}: ${JSON.stringify(move(saved.results[name]))}`);
const text = `{
   "discord": ${JSON.stringify(discord)},
   "key": ${JSON.stringify(parts.slice(0, 3).join(":"))},
   "base": ${base},
   "end": ${base + saved.end - saved.base},
   "results": {
${lines.join(",\n")}
   }
}
`;
const file = join(repo, "crates/runtime-desktop/located", `${target}.json`);
writeFileSync(file, text);
console.log(`${names.length} places for Discord ${discord}, ${parts.slice(0, 3).join(":")}\nPLACES-OK ${file}`);
