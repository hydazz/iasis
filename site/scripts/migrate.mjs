import { execFileSync } from "node:child_process";

import config from "../cloudflare.config.ts";

// cf migrations require an ID even for local databases. Never provision a new
// remote database when the existing waitlist cannot be resolved.
const local = process.argv.includes("--local");
const { name, id } = config({ mode: local ? "development" : "production", isPreview: false }).worker
  .env.WAITLIST;
function remoteId() {
  const output = execFileSync("cf", ["d1", "list", "--name", name], { encoding: "utf8" });
  const matches = JSON.parse(output).filter((db) => db.name === name);
  if (matches.length !== 1 || !matches[0].uuid)
    throw new Error(`Expected one D1 database named ${name}`);
  return matches[0].uuid;
}

execFileSync("cf", ["d1", "migrations", "apply", ...(local ? [id, "--local"] : [remoteId()])], {
  stdio: "inherit",
});
