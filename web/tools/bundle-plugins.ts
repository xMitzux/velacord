import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

interface Plugin {
   name: string;
   manifest: { description: string; platform?: string | string[]; warning?: string; unlisted?: boolean };
}

const repo = fileURLToPath(new URL("../..", import.meta.url));
const sources = join(repo, "plugins");
const [option, folder, ...picked] = process.argv.slice(2);
if (option && (option !== "--out" || !folder)) {
   console.error("usage: node web/tools/bundle-plugins.ts [--out <folder> [plugin...]]");
   process.exit(1);
}

const known = readdirSync(sources).filter((name) => existsSync(join(sources, name, "Cargo.toml")));
const missing = picked.filter((name) => !known.includes(name));
if (missing.length) {
   console.error(`plugins/ has no ${missing.join(", ")}`);
   process.exit(1);
}

const out = folder ?? join(repo, "web", "plugins");
const [program, ...start] = process.env.PLUGIN_PACK
   ? [process.env.PLUGIN_PACK]
   : ["cargo", "run", "--quiet", "--release", "--manifest-path", join(repo, "Cargo.toml"), "-p", "plugin-pack", "--"];
const names = (picked.length ? picked : known).sort();
const pack = spawnSync(program, [...start, ...(folder ? ["--dev"] : []), ...names.map((name) => join(sources, name)), "--out", out], {
   stdio: ["ignore", "pipe", "inherit"],
   encoding: "utf8",
   maxBuffer: 1 << 28,
});
if (pack.error) throw pack.error;
if (pack.status !== 0) process.exit(pack.status ?? 1);

const plugins: Plugin[] = pack.stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line));
if (!folder) {
   const listed = plugins
      .filter(({ manifest }) => !manifest.unlisted)
      .map(({ name, manifest: { description, platform, warning } }) => ({ name, description, platform, warning: warning || undefined, format: "wasm" }))
      .sort((one, two) => one.name.localeCompare(two.name));
   writeFileSync(join(out, "index.json"), `${JSON.stringify(listed, null, 2)}\n`);
}
console.log(`packed ${plugins.length} plugins into ${out}`);
