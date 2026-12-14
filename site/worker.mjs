export default {
  async fetch(request, environment) {
    const [, maybeFilename] =
      /^\/downloads\/(Stargaze-\d+\.\d+\.\d+\.dmg)$/.exec(new URL(request.url).pathname) ?? [];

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
