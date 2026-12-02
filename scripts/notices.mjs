// Generates THIRD_PARTY_NOTICES (LIC-001): Rust crates through cargo-about (about.toml,
// about.hbs), then the production JavaScript packages bundled into the UI.
//
//   pnpm notices
//
// Needs `cargo install cargo-about --locked --features cli`.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const run = (cmd, args) =>
  execFileSync(cmd, args, { cwd: root, encoding: "utf8", shell: true, maxBuffer: 64 * 1024 * 1024 });

// cargo-about refuses to write to a pipe under PowerShell; write to a file instead.
const rustFile = resolve(root, "target", "rust-notices.txt");
mkdirSync(dirname(rustFile), { recursive: true });
run("cargo", ["about", "generate", "--fail", "-o", rustFile, "about.hbs"]);
const rust = readFileSync(rustFile, "utf8");

const packages = JSON.parse(
  run("pnpm", ["exec", "license-checker-rseidelsohn", "--production", "--excludePrivatePackages", "--json"]),
);
const js = Object.entries(packages)
  .sort(([a], [b]) => a.localeCompare(b))
  .map(([name, info]) => {
    const file =
      info.licenseFile && existsSync(info.licenseFile) ? readFileSync(info.licenseFile, "utf8") : "";
    const text = /licen[cs]e|copyright/i.test(file) ? file.trim() : `License: ${info.licenses}`;
    return [
      "--------------------------------------------------------------------------------",
      `${name} (${info.licenses})${info.repository ? ` ${info.repository}` : ""}`,
      "",
      text,
      "",
    ].join("\n");
  })
  .join("\n");

const out = [
  rust.trimEnd(),
  "",
  "================================================================================",
  "JAVASCRIPT PACKAGES",
  "================================================================================",
  "",
  js,
].join("\n");
writeFileSync(resolve(root, "THIRD_PARTY_NOTICES"), out.replace(/\r\n/g, "\n"));
console.log(`THIRD_PARTY_NOTICES: ${Object.keys(packages).length} JavaScript packages plus the Rust crates`);
