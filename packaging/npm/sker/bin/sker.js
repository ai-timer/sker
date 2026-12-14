#!/usr/bin/env node
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const PLATFORM_PACKAGES = {
  "darwin-arm64": "@ai-timer/sker-darwin-arm64",
  "darwin-x64": "@ai-timer/sker-darwin-x64",
  "linux-x64-musl": "@ai-timer/sker-linux-x64-musl",
  "linux-arm64-musl": "@ai-timer/sker-linux-arm64-musl",
  "win32-x64": "@ai-timer/sker-win32-x64",
};

const FALLBACK_HINT =
  "cargo binstall --git https://github.com/ai-timer/sker sker, " +
  "or download an archive from https://github.com/ai-timer/sker/releases";

function fail(message) {
  process.stderr.write(`@ai-timer/sker: ${message}\n`);
  process.exit(1);
}

function resolvePlatformKey() {
  const { platform, arch } = process;
  if (platform === "darwin" && arch === "arm64") return "darwin-arm64";
  if (platform === "darwin" && arch === "x64") return "darwin-x64";
  if (platform === "linux" && arch === "x64") return "linux-x64-musl";
  if (platform === "linux" && arch === "arm64") return "linux-arm64-musl";
  if (platform === "win32" && arch === "x64") return "win32-x64";
  return null;
}

const platformKey = resolvePlatformKey();
if (platformKey === null) {
  fail(
    `unsupported platform ${process.platform}-${process.arch}; prebuilt binaries are published for ` +
      `${Object.keys(PLATFORM_PACKAGES).join(", ")}. Use ${FALLBACK_HINT}.`
  );
}

const packageName = PLATFORM_PACKAGES[platformKey];
const binaryName = process.platform === "win32" ? "sker.exe" : "sker";

let packageRoot;
try {
  packageRoot = path.dirname(require.resolve(`${packageName}/package.json`));
} catch {
  fail(
    `the platform package ${packageName} is not installed; reinstall @ai-timer/sker with optional ` +
      `dependencies enabled, or use ${FALLBACK_HINT}.`
  );
}

const binaryPath = path.join(packageRoot, "bin", binaryName);
if (!fs.existsSync(binaryPath)) {
  fail(`the native binary ${binaryPath} is missing from ${packageName}; use ${FALLBACK_HINT}.`);
}

const result = spawnSync(binaryPath, process.argv.slice(2), { stdio: "inherit" });

if (result.error) {
  fail(`failed to execute ${binaryPath}: ${result.error.message}`);
}

if (typeof result.status === "number") {
  process.exit(result.status);
}

if (result.signal) {
  process.stderr.write(`@ai-timer/sker: native binary terminated by signal ${result.signal}\n`);
  process.exit(1);
}

process.exit(0);
