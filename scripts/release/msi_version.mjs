#!/usr/bin/env node
/**
 * Derive a WiX/MSI-compatible version string from Tauri's SemVer app version.
 * Windows Installer restricts the optional pre-release/revision segment to a
 * numeric identifier <= 65535.
 */

import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const SEMVER_RE = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/;

/**
 * Resolve whether an app version is directly usable by WiX MSI or needs an override.
 * @param {string} appVersion
 * @returns {{ compatible: boolean, msiVersion: string }}
 */
export function resolveMsiVersion(appVersion) {
  if (typeof appVersion !== "string") {
    throw new TypeError(`appVersion must be a string, got ${typeof appVersion}`);
  }
  const match = SEMVER_RE.exec(appVersion);
  if (!match) {
    throw new Error(`Invalid SemVer app version: ${appVersion}`);
  }

  const [, major, minor, patch, pre] = match;
  if (!pre) {
    return { compatible: true, msiVersion: appVersion };
  }

  if (/^\d+$/.test(pre) && String(Number(pre)) === pre && Number(pre) <= 65535) {
    return { compatible: true, msiVersion: appVersion };
  }

  const trailingDigits = pre.match(/(\d+)$/);
  let msiVersion = `${major}.${minor}.${patch}`;
  if (trailingDigits && Number(trailingDigits[1]) <= 65535) {
    msiVersion = `${major}.${minor}.${patch}-${Number(trailingDigits[1])}`;
  }

  return { compatible: false, msiVersion };
}

function runCli(args) {
  const [confPath, overrideOutPath, explicitVersion] = args;
  if (!confPath) {
    console.error(
      "Usage: node msi_version.mjs <tauri-conf-path> [override-out-path] [version-override]",
    );
    process.exit(1);
  }

  const conf = JSON.parse(fs.readFileSync(path.resolve(confPath), "utf8"));
  const rawVersion = (explicitVersion || process.env.APP_VERSION || conf.version || "").replace(
    /^v/,
    "",
  );
  const { compatible, msiVersion } = resolveMsiVersion(rawVersion);
  if (compatible) {
    console.log("compatible");
    return;
  }

  if (overrideOutPath) {
    const resolvedOut = path.resolve(overrideOutPath);
    fs.mkdirSync(path.dirname(resolvedOut), { recursive: true });
    fs.writeFileSync(resolvedOut, JSON.stringify({ version: msiVersion }, null, 2) + "\n", "utf8");
  }
  console.log(`override:${msiVersion}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  runCli(process.argv.slice(2));
}
