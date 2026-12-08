// Makes the release signing key, once (run it yourself, from the repo root):
//
//   node agent-rs/release/release-key.mjs
//
// 1. Creates an Ed25519 key pair.
// 2. Creates the GitHub environment "release-signing" (v* tags only) and
//    stores the private key there as the secret RELEASE_SIGNING_KEY, through
//    `gh` (signed in, with admin rights on the repository).
// 3. Saves a backup of the private key in your home folder: move it to your
//    password manager and delete the file. Lose it and agents can only be
//    moved to a new key by a release signed with this one.
// 4. Adds the public key to agent-rs/data/release-keys.txt (commit that).
//
// The private key is never printed.
import { generateKeyPairSync } from "node:crypto";
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const REPO = process.argv[2] || "RyanTech00/claude-telemetry";
const ENV = "release-signing";
const keysFile = new URL("../data/release-keys.txt", import.meta.url);
const backup = join(homedir(), "cc-telemetry-release-signing-key.txt");

const hasKey = readFileSync(keysFile, "utf8")
  .split("\n")
  .some((l) => /^[0-9a-f]{64}$/i.test(l.split("#")[0].trim()));
if (hasKey && !process.argv.includes("--rotate")) {
  console.error("agent-rs/data/release-keys.txt already has a key. To add a second one, run again with --rotate.");
  process.exit(1);
}
if (existsSync(backup)) {
  console.error(`${backup} already exists: move it to your password manager first.`);
  process.exit(1);
}

const gh = (args, input) => {
  const r = spawnSync("gh", args, { input, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"] });
  if (r.status !== 0) {
    console.error(`gh ${args.slice(0, 3).join(" ")} failed: ${(r.stderr || r.error || "").toString().trim()}`);
    process.exit(1);
  }
  return r.stdout;
};

const { privateKey, publicKey } = generateKeyPairSync("ed25519");
const secret = privateKey.export({ format: "der", type: "pkcs8" }).toString("base64");
const pub = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url").toString("hex");

// The environment, limited to v* tags.
gh(["api", "-X", "PUT", `repos/${REPO}/environments/${ENV}`, "--input", "-"],
  JSON.stringify({ deployment_branch_policy: { protected_branches: false, custom_branch_policies: true } }));
const policies = JSON.parse(gh(["api", `repos/${REPO}/environments/${ENV}/deployment-branch-policies`]));
if (!(policies.branch_policies || []).some((p) => p.name === "v*" && p.type === "tag")) {
  gh(["api", "-X", "POST", `repos/${REPO}/environments/${ENV}/deployment-branch-policies`, "--input", "-"],
    JSON.stringify({ name: "v*", type: "tag" }));
}

// The secret, from stdin (never on a command line).
gh(["secret", "set", "RELEASE_SIGNING_KEY", "--env", ENV, "--repo", REPO], secret);

writeFileSync(backup, secret + "\n", { mode: 0o600 });
appendFileSync(keysFile, `${pub}  # added ${new Date().toISOString().slice(0, 10)}\n`);

console.log(`Done.
- Secret RELEASE_SIGNING_KEY stored in the "${ENV}" environment of ${REPO} (v* tags only).
- Backup of the private key: ${backup}
  Move it to your password manager now, then delete the file.
- Public key ${pub} added to agent-rs/data/release-keys.txt.`);
