#!/usr/bin/env node

const { spawn } = require("node:child_process");

const packageMap = {
  "darwin-arm64": "@un4gt/grok-search-darwin-arm64",
  "darwin-x64": "@un4gt/grok-search-darwin-x64",
  "linux-arm64": "@un4gt/grok-search-linux-arm64-gnu",
  "linux-x64": "@un4gt/grok-search-linux-x64-gnu",
  "win32-x64": "@un4gt/grok-search-win32-x64-msvc"
};

function resolveBinaryPackage() {
  const key = `${process.platform}-${process.arch}`;
  const pkgName = packageMap[key];
  if (!pkgName) {
    console.error(
      `Unsupported platform ${process.platform}/${process.arch}. ` +
        `Install a native binary from GitHub Releases instead.`
    );
    process.exit(1);
  }

  try {
    return require(pkgName);
  } catch (error) {
    console.error(
      `The platform package ${pkgName} is not installed. ` +
        `Reinstall @un4gt/grok-search for this platform or use a native binary.\n${error.message}`
    );
    process.exit(1);
  }
}

const binaryPath = resolveBinaryPackage();
const child = spawn(binaryPath, process.argv.slice(2), {
  env: process.env,
  stdio: "inherit",
  windowsHide: false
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
