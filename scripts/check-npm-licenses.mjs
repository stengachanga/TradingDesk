#!/usr/bin/env node
/**
 * Fail the build if any installed npm package is AGPL (or Affero GPL).
 * Core policy: copyleft must not enter the tree. Scan ui/node_modules.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const modulesRoot = path.join(repoRoot, "ui", "node_modules");
const forbidden = /agpl|affero/i;
const hits = [];

if (!fs.existsSync(modulesRoot)) {
  console.error("ui/node_modules is missing. Run `npm ci` in ui/ first.");
  process.exit(2);
}

function licenseText(pkg) {
  const parts = [];
  if (typeof pkg.license === "string") parts.push(pkg.license);
  else if (pkg.license && typeof pkg.license.type === "string") {
    parts.push(pkg.license.type);
  }
  if (Array.isArray(pkg.licenses)) {
    for (const item of pkg.licenses) {
      if (typeof item === "string") parts.push(item);
      else if (item && typeof item.type === "string") parts.push(item.type);
    }
  }
  return parts.join(" | ");
}

function visit(dir) {
  let entries;
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }

  const pkgPath = path.join(dir, "package.json");
  if (dir !== modulesRoot && fs.existsSync(pkgPath)) {
    try {
      const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
      const text = licenseText(pkg);
      if (forbidden.test(text) || forbidden.test(pkg.licenseFile ?? "")) {
        hits.push(`${pkg.name ?? path.basename(dir)}@${pkg.version ?? "?"} (${text || "unknown"})`);
      }
    } catch {
      // ignore unreadable package.json
    }
  }

  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    if (entry.name === ".bin" || entry.name === ".package-lock.json") continue;
    visit(path.join(dir, entry.name));
  }
}

visit(modulesRoot);

if (hits.length > 0) {
  console.error("AGPL / Affero GPL packages are not allowed:\n");
  for (const hit of hits) console.error(`  - ${hit}`);
  process.exit(1);
}

console.log("npm license check: no AGPL packages found.");
