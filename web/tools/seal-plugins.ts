import { createHash, randomBytes } from "node:crypto";
import { readFileSync, writeFileSync, readdirSync, mkdirSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const src = join(here, "../../crates/runtime/src");
const mask = readFileSync(join(src, "seal.mask"));
const lock = readFileSync(join(src, "seal.lock"));
const key = Buffer.from(mask.map((b, i) => b ^ lock[i]));
const magic = Buffer.from("VLC\x01", "latin1");

export function seal(plain) {
   if (plain.subarray(0, 4).equals(magic)) return plain;
   const nonce = randomBytes(16);
   const body = Buffer.from(plain);
   for (let at = 0, block = 0n; at < body.length; at += 32, block++) {
      const counter = Buffer.alloc(8);
      counter.writeBigUInt64LE(block);
      const pad = createHash("sha256").update(key).update(nonce).update(counter).digest();
      for (let i = 0; i < 32 && at + i < body.length; i++) body[at + i] ^= pad[i];
   }
   return Buffer.concat([magic, nonce, body]);
}

const [from, to, ...names] = process.argv.slice(2);
if (from && to) {
   mkdirSync(to, { recursive: true });
   const pick = names.length ? new Set(names) : null;
   let count = 0;
   for (const file of readdirSync(from)) {
      if (!file.endsWith(".wasm")) continue;
      if (pick && !pick.has(file.slice(0, -5))) continue;
      writeFileSync(join(to, file), seal(readFileSync(join(from, file))));
      count++;
   }
   console.log(`sealed ${count} plugins into ${to}`);
}
