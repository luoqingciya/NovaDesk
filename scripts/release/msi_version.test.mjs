import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { resolveMsiVersion } from "./msi_version.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..", "..");
const SCRIPT_PATH = path.join(__dirname, "msi_version.mjs");
const TAURI_CONF_PATH = path.join(REPO_ROOT, "client", "app", "src-tauri", "tauri.conf.json");

test("resolveMsiVersion handles stable and numeric pre-release versions directly", () => {
  assert.deepEqual(resolveMsiVersion("0.1.0"), { compatible: true, msiVersion: "0.1.0" });
  assert.deepEqual(resolveMsiVersion("0.1.0-1"), { compatible: true, msiVersion: "0.1.0-1" });
});

test("resolveMsiVersion derives numeric pre-release versions for alphanumeric tags", () => {
  assert.deepEqual(resolveMsiVersion("0.1.0-Alpha.1"), {
    compatible: false,
    msiVersion: "0.1.0-1",
  });
  assert.deepEqual(resolveMsiVersion("0.1.0-rc.12"), {
    compatible: false,
    msiVersion: "0.1.0-12",
  });
  assert.deepEqual(resolveMsiVersion("0.1.0-alpha"), {
    compatible: false,
    msiVersion: "0.1.0",
  });
  assert.deepEqual(resolveMsiVersion("0.1.0-Alpha.70000"), {
    compatible: false,
    msiVersion: "0.1.0",
  });
});

test("CLI writes override config file for tauri.conf.json and explicit version override", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "novadesk-msi-test-"));
  try {
    const overridePath = path.join(tmpDir, "tauri.msi.tmp.conf.json");
    const stdout = execFileSync(process.execPath, [SCRIPT_PATH, TAURI_CONF_PATH, overridePath], {
      encoding: "utf8",
    }).trim();

    assert.equal(stdout, "override:0.1.0-2");
    const written = JSON.parse(fs.readFileSync(overridePath, "utf8"));
    assert.deepEqual(written, { version: "0.1.0-2" });

    const explicitOut = path.join(tmpDir, "tauri.msi.explicit.conf.json");
    const explicitStdout = execFileSync(
      process.execPath,
      [SCRIPT_PATH, TAURI_CONF_PATH, explicitOut, "v0.1.0-Alpha.3"],
      { encoding: "utf8" },
    ).trim();
    assert.equal(explicitStdout, "override:0.1.0-3");
    assert.deepEqual(JSON.parse(fs.readFileSync(explicitOut, "utf8")), { version: "0.1.0-3" });
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});
