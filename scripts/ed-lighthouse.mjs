import { createRequire } from "node:module";
import { existsSync } from "node:fs";

const url = process.argv[2];
if (!url) process.exit(2);
const root = existsSync("/tmp/lh/node_modules/lighthouse/package.json") ? "/tmp/lh/package.json" : "";
if (!root) process.exit(3);
const require = createRequire(root);
const lighthouse = require("lighthouse").default;
const chromeLauncher = require("chrome-launcher");

const blocked = [
  "*googletagmanager.com*",
  "*google-analytics.com*",
  "*mc.yandex.ru*",
  "*mc.yandex.com*",
  "*google.com/g/collect*",
  "*/g/collect*",
];

const chrome = await chromeLauncher.launch({
  chromePath: process.env.CHROME_PATH || undefined,
  chromeFlags: ["--headless=new", "--no-sandbox", "--disable-gpu"],
});
try {
  const result = await lighthouse(url, {
    port: chrome.port,
    onlyCategories: ["performance"],
    formFactor: "mobile",
    screenEmulation: { mobile: true, width: 390, height: 844, deviceScaleFactor: 2, disabled: false },
  }, {
    extends: "lighthouse:default",
    settings: { onlyCategories: ["performance"], blockedUrlPatterns: blocked },
  });
  const lcp = result?.lhr?.audits?.["largest-contentful-paint"]?.numericValue;
  const score = result?.lhr?.categories?.performance?.score;
  if (typeof lcp !== "number") process.exit(4);
  process.stdout.write(JSON.stringify({
    connected: true,
    lcp_ms: Math.round(lcp),
    performance: typeof score === "number" ? Math.round(score * 100) : null,
  }));
} finally {
  await chrome.kill();
}
