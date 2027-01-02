#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const WEB_DIR = join(ROOT, "frontend", "apps", "web");
const DIST_DIR = join(WEB_DIR, "dist");
const PNPM = process.platform === "win32" ? "pnpm.cmd" : "pnpm";

function run(command, args, options = {}) {
  console.log(`==> ${command} ${args.join(" ")}`);
  const result = spawnSync(command, args, {
    cwd: ROOT,
    stdio: "inherit",
    env: process.env,
    shell: process.platform === "win32",
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`Command failed (${result.status ?? "terminated"}): ${command}`);
  }
}

function resolveSiteId() {
  if (process.env.NETLIFY_SITE_ID?.trim()) return process.env.NETLIFY_SITE_ID.trim();

  const stateFiles = [
    join(WEB_DIR, ".netlify", "state.json"),
    join(ROOT, ".netlify", "state.json"),
  ];
  for (const file of stateFiles) {
    if (!existsSync(file)) continue;
    try {
      const state = JSON.parse(readFileSync(file, "utf8"));
      if (typeof state.siteId === "string" && state.siteId.trim()) {
        console.log(`==> Netlify site resolved from ${file}`);
        return state.siteId.trim();
      }
    } catch {
      throw new Error(`Netlify link file is invalid JSON: ${file}`);
    }
  }
  return null;
}

function ensureSiteId() {
  const existingSiteId = resolveSiteId();
  if (existingSiteId) return existingSiteId;

  console.log("==> No saved Netlify site link found. Link this repository to its existing production site now.");
  run(PNPM, ["--package=netlify-cli", "dlx", "netlify", "link"]);

  const linkedSiteId = resolveSiteId();
  if (!linkedSiteId) {
    throw new Error(
      "Netlify linking completed without saving a site ID. Link the existing Qoin production site and retry."
    );
  }
  console.log("==> Netlify site link saved locally for future deployments.");
  return linkedSiteId;
}

try {
  if (!existsSync(join(ROOT, "package.json"))) {
    throw new Error("Repository root package.json was not found.");
  }

  const branch = spawnSync("git", ["branch", "--show-current"], {
    cwd: ROOT,
    encoding: "utf8",
    windowsHide: true,
  });
  if (branch.status !== 0) throw new Error("Unable to determine the current Git branch.");
  const currentBranch = branch.stdout.trim();
  if (currentBranch !== "master") {
    throw new Error(`Refusing production deployment from "${currentBranch || "detached HEAD"}". Check out master first.`);
  }

  const siteId = ensureSiteId();
  const apiUrl = (
    process.env.VITE_QOIN_API_URL || "https://qoin-full-repo.onrender.com"
  ).replace(/\/$/, "");
  let parsedApiUrl;
  try {
    parsedApiUrl = new URL(apiUrl);
  } catch {
    throw new Error(`VITE_QOIN_API_URL is not a valid absolute URL: ${apiUrl}`);
  }
  if (
    parsedApiUrl.protocol !== "https:" ||
    ["localhost", "127.0.0.1", "::1"].includes(parsedApiUrl.hostname)
  ) {
    throw new Error(
      `Refusing production build with non-public API URL "${apiUrl}". Set VITE_QOIN_API_URL to the deployed HTTPS gateway.`
    );
  }
  process.env.VITE_QOIN_API_URL = apiUrl;

  console.log(`==> Deploying branch: ${currentBranch}`);
  console.log(`==> Netlify site ID: ${siteId}`);
  console.log(`==> Using Qoin API: ${process.env.VITE_QOIN_API_URL}`);

  run(PNPM, ["--version"]);
  run(PNPM, ["install", "--no-frozen-lockfile"]);
  run(PNPM, ["--filter", "@qoin/react-web", "build"]);

  const indexHtml = join(DIST_DIR, "index.html");
  if (!existsSync(indexHtml) || statSync(indexHtml).size === 0) {
    throw new Error(`Web build did not produce a non-empty file: ${indexHtml}`);
  }

  const { writeFileSync } = await import("node:fs");
  const redirectsPath = join(DIST_DIR, "_redirects");
  const existingRedirects = existsSync(redirectsPath)
    ? readFileSync(redirectsPath, "utf8").trim()
    : "";
  const spaFallback = "/*    /index.html   200";
  const redirects = [existingRedirects, spaFallback].filter(Boolean).join("\n") + "\n";
  writeFileSync(redirectsPath, redirects, "utf8");
  console.log(`==> Production build verified: ${DIST_DIR}`);

  run(PNPM, ["--package=netlify-cli", "dlx", "netlify", "deploy", "--prod", "--dir", DIST_DIR, "--site", siteId]);
  console.log("==> Netlify production deployment completed.");
} catch (error) {
  console.error(`ERROR: ${error.message}`);
  process.exitCode = 1;
}
