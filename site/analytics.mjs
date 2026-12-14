const encoder = new TextEncoder();
const DAY_LENGTH = "YYYY-MM-DD".length;
const USER_AGENT_LIMIT = 256;
const WRITE = `INSERT INTO usage_counts (day, kind, subject, source, country, version)
  VALUES (?, ?, ?, ?, ?, ?)
  ON CONFLICT(day, kind, subject, version) DO UPDATE SET hits = hits + 1
  WHERE excluded.kind != 'active'`;

async function digest(secret, value) {
  const key = await crypto.subtle.importKey(
    "raw", encoder.encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"],
  );
  const signature = await crypto.subtle.sign("HMAC", key, encoder.encode(value));

  return btoa(String.fromCharCode(...new Uint8Array(signature)));
}

function getSource(request) {
  const url = new URL(request.url);
  const maybeSource = url.searchParams.get("utm_source")?.toLowerCase();

  if (maybeSource && /^[a-z0-9_-]{1,40}$/.test(maybeSource)) {
    return `utm:${maybeSource}`;
  }

  const referrer = request.headers.get("Referer") ?? "";
  const maybeReferrer = URL.canParse(referrer) ? new URL(referrer) : undefined;

  if (!maybeReferrer || !["http:", "https:"].includes(maybeReferrer.protocol)) {
    return "direct";
  }

  if (!maybeReferrer.hostname.includes(".") || /[0-9]$/.test(maybeReferrer.hostname)) {
    return "direct";
  }

  return maybeReferrer.hostname === url.hostname ? "site" : maybeReferrer.hostname;
}

async function record(environment, kind, identity, source, country, version) {
  const day = new Date().toISOString().slice(0, DAY_LENGTH);
  const subject = await digest(
    environment.ANALYTICS_KEY,
    kind === "active" ? `app:${identity}` : `web:${day}:${identity}`,
  );

  await environment.ANALYTICS.prepare(WRITE).bind(day, kind, subject, source, country, version).run();
}

export function countWeb(request, environment, context, kind, version = "") {
  const maybeAddress = request.headers.get("CF-Connecting-IP");
  const agent = request.headers.get("User-Agent") ?? "";

  if (
    !maybeAddress || request.method !== "GET" || request.headers.get("DNT") === "1" ||
    request.headers.get("Sec-GPC") === "1" || request.cf?.botManagement?.verifiedBot ||
    /bot|crawler|spider|preview|curl\/|wget\//i.test(agent) ||
    /prefetch/i.test(request.headers.get("Sec-Purpose") ?? request.headers.get("Purpose") ?? "")
  ) {
    return;
  }

  context.waitUntil(
    record(environment, kind, `${maybeAddress}:${agent.slice(0, USER_AGENT_LIMIT)}`,
      getSource(request), request.cf?.country ?? "XX", version)
      .catch(() => console.error("Could not record web count")),
  );
}

export async function countActive(request, environment) {
  const version = request.headers.get("X-Stargaze-Version") ?? "";
  const installation = request.headers.get("X-Stargaze-Installation") ?? "";

  if (request.method !== "POST") {
    return new Response(null, { status: 405, headers: { Allow: "POST" } });
  }

  if (!/^[a-f0-9]{32}$/.test(installation) || !/^\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(version)) {
    return new Response(null, { status: 400 });
  }

  const { success: isAllowed } = await environment.ACTIVITY_LIMIT.limit({
    key: request.headers.get("CF-Connecting-IP") ?? "unknown",
  });

  if (!isAllowed) {
    return new Response(null, { status: 429 });
  }

  await record(environment, "active", installation, "", "", version);

  return new Response(null, { status: 204 });
}
