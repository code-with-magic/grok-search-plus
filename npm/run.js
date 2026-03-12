#!/usr/bin/env node

const { spawn } = require("node:child_process");
const { existsSync } = require("node:fs");
const { join } = require("node:path");

const projectRoot = join(__dirname, "..");
const releaseBinary = join(projectRoot, "target", "release", process.platform === "win32" ? "grok-search.exe" : "grok-search");
const debugBinary = join(projectRoot, "target", "debug", process.platform === "win32" ? "grok-search.exe" : "grok-search");
const explicitBinary = process.env.GROK_SEARCH_BIN;

const commandAndArgs = explicitBinary
  ? [explicitBinary, process.argv.slice(2)]
  : existsSync(releaseBinary)
    ? [releaseBinary, process.argv.slice(2)]
    : existsSync(debugBinary)
      ? [debugBinary, process.argv.slice(2)]
      : ["cargo", ["run", "--quiet", "--release", "--", ...process.argv.slice(2)]];

const child = spawn(commandAndArgs[0], commandAndArgs[1], {
  cwd: projectRoot,
  env: process.env,
  stdio: "inherit",
  shell: false
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
  } else {
    process.exit(code ?? 1);
  }
});

child.on("error", (error) => {
  console.error(`Failed to launch grok-search: ${error.message}`);
  process.exit(1);
});
