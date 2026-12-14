import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";

import worker from "./worker.mjs";

const ORIGIN = "https://stargaze.maksimir.dev";
const DOWNLOAD = "/downloads/Stargaze-0.1.1.dmg";
const HEADERS = {
  "CF-Connecting-IP": "192.0.2.1",
  "User-Agent": "Test browser",
  "Referer": "https://example.org/private?email=private",
};
const INSTALLATION = "a".repeat(32);
const APP_HEADERS = {
  "X-Stargaze-Version": "0.1.1",
  "X-Stargaze-Installation": INSTALLATION,
};

function setup() {
  const database = new DatabaseSync(":memory:");
  database.exec(readFileSync(new URL("./migrations/0001_usage.sql", import.meta.url), "utf8"));

  return {
    database,
    environment: {
      ACTIVITY_LIMIT: { limit: async () => ({ success: true }) },
      ANALYTICS_KEY: "test",
      ANALYTICS: {
        prepare(sql) {
          const statement = database.prepare(sql);

          return {
            bind: (...params) => ({ run: () => statement.run(...params) }),
            run: () => statement.run(),
          };
        },
      },
      ASSETS: { fetch: async () => new Response("landing page") },
      DOWNLOADS: { get: async () => ({ size: 3, body: "dmg", httpEtag: '"example"' }) },
    },
  };
}

async function send(environment, route, headers = HEADERS, method = "GET") {
  const pending = [];
  const request = new Request(ORIGIN + route, { headers, method });
  const response = await worker.fetch(request, environment, {
    waitUntil: (promise) => pending.push(promise),
  });

  await Promise.all(pending);

  return response.status;
}

test("daily views and installer requests deduplicate while retaining the first source", async () => {
  const { database, environment } = setup();
  await send(environment, "/");
  await send(environment, "/?utm_source=ignored");
  await send(environment, DOWNLOAD);
  await send(environment, DOWNLOAD);
  const rows = database.prepare("SELECT * FROM usage_counts ORDER BY kind").all();
  const [download, visit] = rows;
  assert.equal(rows.length, 2);
  assert.equal(download.hits, 2);
  assert.equal(download.version, "0.1.1");
  assert.equal(visit.hits, 2);
  assert.equal(visit.source, "example.org");
  assert.equal(download.subject, visit.subject);
  assert.doesNotMatch(JSON.stringify(rows), /192\.0\.2|private|Test browser/);
  database.exec(readFileSync(new URL("./report.sql", import.meta.url), "utf8"));
});

test("respects browser privacy choices and skips bots, prefetches, HEAD and missing downloads", async () => {
  const { database, environment } = setup();

  for (const headers of [{ DNT: "1" }, { "Sec-GPC": "1" }, { "User-Agent": "Googlebot" }, { Purpose: "prefetch" }]) {
    await send(environment, "/", { ...HEADERS, ...headers });
  }

  await send(environment, "/", HEADERS, "HEAD");
  environment.DOWNLOADS.get = async () => null;
  assert.equal(await send(environment, DOWNLOAD), 404);
  assert.equal(database.prepare("SELECT COUNT(*) AS total FROM usage_counts").get().total, 0);
});

test("uses campaign attribution and expires old rows", async () => {
  const { database, environment } = setup();
  await send(environment, "/?utm_source=Newsletter");
  assert.equal(database.prepare("SELECT source FROM usage_counts").get().source, "utm:newsletter");
  database.exec("UPDATE usage_counts SET day = date('now', '-90 days')");
  await worker.scheduled({}, environment);
  assert.equal(database.prepare("SELECT COUNT(*) AS total FROM usage_counts").get().total, 0);
});

test("app reports are distinct from web traffic and repeated submissions count once", async () => {
  const { database, environment } = setup();
  assert.equal(await send(environment, "/api/active", APP_HEADERS), 405);
  assert.equal(await send(environment, "/api/active", {}, "POST"), 400);
  assert.equal(await send(environment, "/api/active", APP_HEADERS, "POST"), 204);
  assert.equal(await send(environment, "/api/active", APP_HEADERS, "POST"), 204);
  const rows = database.prepare("SELECT * FROM usage_counts").all();
  const [active] = rows;
  assert.equal(rows.length, 1);
  assert.equal(active.kind, "active");
  assert.equal(active.hits, 1);
  assert.equal(active.country, "");
  assert.equal(active.source, "");
  assert.notEqual(active.subject, INSTALLATION);
});

test("rate-limited reports never reach storage", async () => {
  const { database, environment } = setup();
  environment.ACTIVITY_LIMIT.limit = async () => ({ success: false });
  assert.equal(await send(environment, "/api/active", APP_HEADERS, "POST"), 429);
  assert.equal(database.prepare("SELECT COUNT(*) AS total FROM usage_counts").get().total, 0);
});
