// Signs a release's SHA256SUMS with the Ed25519 key in RELEASE_SIGNING_KEY
// (base64 PKCS#8, a secret of the release-signing environment) and writes
// SHA256SUMS.sig next to it: the signature as 128 hex characters.
//
//   node agent-rs/release/sign-sums.mjs assets/SHA256SUMS
//
// Refuses if the key's public half isn't in agent-rs/data/release-keys.txt,
// since agents would then refuse the release.
// `--test-fixture` writes tests/fixtures/node-signature.txt with the fixed
// test seed, which the Rust tests check.
import { createPrivateKey, createPublicKey, sign } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url);
const rawPublic = (key) => Buffer.from(createPublicKey(key).export({ format: "jwk" }).x, "base64url").toString("hex");
const fromSeed = (seed) =>
  createPrivateKey({ key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), seed]), format: "der", type: "pkcs8" });

if (process.argv[2] === "--test-fixture") {
  const key = fromSeed(Buffer.alloc(32, 7));
  const sig = sign(null, Buffer.from("cc-telemetry signing test\n"), key).toString("hex");
  writeFileSync(new URL("../tests/fixtures/node-signature.txt", here), sig + "\n");
  console.log("test signature written");
  process.exit(0);
}

const file = process.argv[2];
if (!file) throw new Error("usage: sign-sums.mjs <SHA256SUMS>");
const secret = (process.env.RELEASE_SIGNING_KEY || "").trim();
if (!secret) {
  console.error("::error::RELEASE_SIGNING_KEY is not set (release-signing environment)");
  process.exit(1);
}
const key = createPrivateKey({ key: Buffer.from(secret, "base64"), format: "der", type: "pkcs8" });
if (key.asymmetricKeyType !== "ed25519") throw new Error("RELEASE_SIGNING_KEY is not an Ed25519 key");

const trusted = readFileSync(new URL("../data/release-keys.txt", here), "utf8")
  .split("\n")
  .map((l) => l.split("#")[0].trim().toLowerCase())
  .filter(Boolean);
const pub = rawPublic(key);
if (!trusted.includes(pub)) {
  console.error(`::error::the signing key (public ${pub}) is not in agent-rs/data/release-keys.txt`);
  process.exit(1);
}

const sig = sign(null, readFileSync(file), key).toString("hex");
writeFileSync(`${file}.sig`, sig + "\n");
console.log(`${file}.sig written (key ${pub})`);
