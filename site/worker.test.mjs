import assert from "node:assert/strict";
import test from "node:test";
import worker from "./worker.mjs";

const FILENAME = "Stargaze-0.1.0.dmg";
const INSTALLER_URL = `https://stargaze.maksimir.dev/downloads/${FILENAME}`;
const METADATA = { size: 3, httpEtag: '"example"' };

test("serves the versioned installer with a download filename", async () => {
  const response = await worker.fetch(new Request(INSTALLER_URL), {
    DOWNLOADS: {
      async get(filename) {
        assert.equal(filename, FILENAME);

        return { ...METADATA, body: "dmg" };
      },
    },
  });

  assert.equal(response.status, 200);
  assert.equal(response.headers.get("Content-Disposition"), `attachment; filename="${FILENAME}"`);
  assert.equal(response.headers.get("Content-Type"), "application/x-apple-diskimage");
  assert.equal(await response.text(), "dmg");
});

test("HEAD reads only metadata", async () => {
  const response = await worker.fetch(new Request(INSTALLER_URL, { method: "HEAD" }), {
    DOWNLOADS: { head: async () => METADATA },
  });

  assert.equal(response.headers.get("Content-Length"), String(METADATA.size));
  assert.equal(response.body, null);
});

test("missing releases and unrelated paths return 404", async () => {
  const missing = await worker.fetch(new Request(INSTALLER_URL), { DOWNLOADS: { get: async () => null } });
  const unrelated = await worker.fetch(new Request("https://stargaze.maksimir.dev/downloads/private"), {});

  assert.equal(missing.status, 404);
  assert.equal(unrelated.status, 404);
});

test("rejects writes before accessing storage", async () => {
  const response = await worker.fetch(new Request(INSTALLER_URL, { method: "PUT" }), {});

  assert.equal(response.status, 405);
});
