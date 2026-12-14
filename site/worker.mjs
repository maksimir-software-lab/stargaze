import { countActive, countWeb } from "./analytics.mjs";

export default {
  async scheduled(_event, environment) {
    await environment.ANALYTICS.prepare(
      "DELETE FROM usage_counts WHERE day < date('now', '-89 days')",
    ).run();
  },

  async fetch(request, environment, context) {
    const { pathname } = new URL(request.url);

    if (pathname === "/") {
      const response = await environment.ASSETS.fetch(request);

      if (response.ok || response.status === 304) {
        countWeb(request, environment, context, "visit");
      }

      return response;
    }

    if (pathname === "/api/active") {
      return countActive(request, environment);
    }

    const [, maybeFilename, maybeVersion] =
      /^\/downloads\/(Stargaze-(\d+\.\d+\.\d+)\.dmg)$/.exec(pathname) ?? [];

    if (!maybeFilename) {
      return new Response("Not found", { status: 404 });
    }

    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response(null, { status: 405, headers: { Allow: "GET, HEAD" } });
    }

    const maybeInstaller = request.method === "HEAD"
      ? await environment.DOWNLOADS.head(maybeFilename)
      : await environment.DOWNLOADS.get(maybeFilename);

    if (!maybeInstaller) {
      return new Response("Installer not found", { status: 404 });
    }

    countWeb(request, environment, context, "download", maybeVersion);

    return new Response(maybeInstaller.body ?? null, {
      headers: {
        "Content-Type": "application/x-apple-diskimage",
        "Content-Disposition": `attachment; filename="${maybeFilename}"`,
        "Content-Length": String(maybeInstaller.size),
        ETag: maybeInstaller.httpEtag,
        "X-Content-Type-Options": "nosniff",
      },
    });
  },
};
