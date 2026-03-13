#!/usr/bin/env node

const fs = require("node:fs");
const path = require("node:path");

const repoRoot = path.resolve(__dirname, "..");
const cargoToml = fs.readFileSync(path.join(repoRoot, "Cargo.toml"), "utf8");
const versionMatch = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
if (!versionMatch) {
  throw new Error("Failed to determine package version from Cargo.toml");
}
const version = versionMatch[1];

const rootTemplate = JSON.parse(fs.readFileSync(path.join(repoRoot, "npm", "root-package.json"), "utf8"));
rootTemplate.version = version;
for (const name of Object.keys(rootTemplate.optionalDependencies)) {
  rootTemplate.optionalDependencies[name] = version;
}

const distDir = path.join(repoRoot, "dist-npm");
fs.rmSync(distDir, { recursive: true, force: true });
fs.mkdirSync(distDir, { recursive: true });

const rootDir = path.join(distDir, "root");
fs.mkdirSync(path.join(rootDir, "bin"), { recursive: true });
fs.writeFileSync(path.join(rootDir, "package.json"), JSON.stringify(rootTemplate, null, 2) + "\n");
fs.copyFileSync(path.join(repoRoot, "npm", "root-bin.js"), path.join(rootDir, "bin", "grok-search.js"));
fs.copyFileSync(path.join(repoRoot, "README.md"), path.join(rootDir, "README.md"));

const platforms = [
  {
    triple: "aarch64-apple-darwin",
    packageName: "@un4gt/grok-search-darwin-arm64",
    dirName: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    binaryName: "grok-search"
  },
  {
    triple: "x86_64-apple-darwin",
    packageName: "@un4gt/grok-search-darwin-x64",
    dirName: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    binaryName: "grok-search"
  },
  {
    triple: "aarch64-unknown-linux-gnu",
    packageName: "@un4gt/grok-search-linux-arm64-gnu",
    dirName: "linux-arm64-gnu",
    os: ["linux"],
    cpu: ["arm64"],
    libc: ["glibc"],
    binaryName: "grok-search"
  },
  {
    triple: "x86_64-unknown-linux-gnu",
    packageName: "@un4gt/grok-search-linux-x64-gnu",
    dirName: "linux-x64-gnu",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["glibc"],
    binaryName: "grok-search"
  },
  {
    triple: "x86_64-pc-windows-msvc",
    packageName: "@un4gt/grok-search-win32-x64-msvc",
    dirName: "win32-x64-msvc",
    os: ["win32"],
    cpu: ["x64"],
    binaryName: "grok-search.exe"
  }
];

for (const platform of platforms) {
  const sourceBinary = path.join(repoRoot, "target", platform.triple, "dist", platform.binaryName);
  if (!fs.existsSync(sourceBinary)) {
    throw new Error(`Expected built binary at ${sourceBinary}`);
  }

  const pkgDir = path.join(distDir, platform.dirName);
  fs.mkdirSync(path.join(pkgDir, "bin"), { recursive: true });

  const packageJson = {
    name: platform.packageName,
    version,
    description: `${rootTemplate.description} (${platform.triple})`,
    license: "MIT",
    homepage: rootTemplate.homepage,
    repository: rootTemplate.repository,
    os: platform.os,
    cpu: platform.cpu,
    files: ["bin", "README.md", "index.js"],
    main: "index.js"
  };

  if (platform.libc) {
    packageJson.libc = platform.libc;
  }

  fs.writeFileSync(path.join(pkgDir, "package.json"), JSON.stringify(packageJson, null, 2) + "\n");
  fs.copyFileSync(path.join(repoRoot, "README.md"), path.join(pkgDir, "README.md"));
  fs.copyFileSync(sourceBinary, path.join(pkgDir, "bin", platform.binaryName));
  fs.writeFileSync(
    path.join(pkgDir, "index.js"),
    `const path = require("node:path");\nmodule.exports = path.join(__dirname, "bin", ${JSON.stringify(platform.binaryName)});\n`
  );
}
