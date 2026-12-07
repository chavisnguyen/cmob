/**
 * Service Worker for cmux-mobile PWA
 * Handles Web Push notifications (VAPID), automatic dismissal, and deep-linking to active sessions.
 * Conforms to RFC 8291 / RFC 8292 standards.
 */

self.addEventListener("install", () => {
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(Promise.all([self.clients.claim(), trimAssetCache()]));
});

// ---- Offline app shell --------------------------------------------------------------------------
// Build assets are content-hashed (`assets/name-HASH.js`), so they are immutable: serve them
// cache-first. That makes relaunches instant and keeps old chunks loadable by a tab that was opened
// before a deploy replaced them. Navigations go to the network first and fall back to the last
// good page when offline.
const ASSET_CACHE = "cmob-assets-v1";
const SHELL_CACHE = "cmob-shell-v1";
const MAX_ASSETS = 300;

async function trimAssetCache() {
  const cache = await caches.open(ASSET_CACHE);
  const keys = await cache.keys();
  // Cache keys keep insertion order: drop the oldest first.
  await Promise.all(
    keys.slice(0, Math.max(0, keys.length - MAX_ASSETS)).map((k) => cache.delete(k)),
  );
}

async function cacheFirst(request) {
  const cache = await caches.open(ASSET_CACHE);
  const hit = await cache.match(request);
  if (hit) return hit;
  const res = await fetch(request);
  if (res.ok) void cache.put(request, res.clone());
  return res;
}

async function networkFirstPage(request) {
  const cache = await caches.open(SHELL_CACHE);
  try {
    const res = await fetch(request);
    if (res.ok) void cache.put("shell", res.clone());
    return res;
  } catch (err) {
    const hit = await cache.match("shell");
    if (hit) return hit;
    throw err;
  }
}

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  if (request.mode === "navigate") {
    event.respondWith(networkFirstPage(request));
  } else if (/\/assets\/[^/]+-[\w-]{8,}\.\w+$/.test(url.pathname)) {
    event.respondWith(cacheFirst(request));
  }
});

async function closeNotificationsByTags(tags) {
  if (!Array.isArray(tags) || tags.length === 0) return;
  const tagSet = new Set(tags.filter((t) => typeof t === "string" && t.length > 0));
  if (tagSet.size === 0) return;
  const open = await self.registration.getNotifications();
  for (const notification of open) {
    if (notification.tag && tagSet.has(notification.tag)) {
      notification.close();
    }
  }
}

self.addEventListener("push", (event) => {
  let payload = {
    title: "cmux Agent Alert",
    body: "Agent turn completed or awaiting approval.",
    tag: "cmux-agent",
    kind: "alert",
    tags: [],
    data: {},
  };

  if (event.data) {
    try {
      payload = Object.assign(payload, event.data.json());
    } catch {
      payload.body = event.data.text();
    }
  }

  if (payload.kind === "dismiss") {
    const tags =
      Array.isArray(payload.tags) && payload.tags.length > 0
        ? payload.tags
        : payload.tag
          ? [payload.tag]
          : [];
    event.waitUntil(closeNotificationsByTags(tags));
    return;
  }

  const category = payload.data?.category;
  const isPermission =
    category === "needs-permission" ||
    category === "cmux-dialog" ||
    payload.title?.toLowerCase().includes("approval") ||
    payload.title?.toLowerCase().includes("permission");
  const isUrgent = isPermission || category === "agent-error" || payload.data?.urgent === true;

  const actions = isPermission
    ? [
        { action: "approve", title: "Approve ⚡" },
        { action: "open", title: "Open Session" },
      ]
    : [{ action: "open", title: "View" }];

  const iconUrl = new URL("cmob-icon-192.png", self.registration.scope).href;
  const badgeUrl = new URL("cmob-badge-96.png", self.registration.scope).href;
  const options = {
    body: payload.body,
    icon: iconUrl,
    badge: badgeUrl,
    tag: payload.tag || "cmux-notification",
    data: payload.data || {},
    actions,
    requireInteraction: isPermission,
    renotify: isUrgent,
  };

  event.waitUntil(self.registration.showNotification(payload.title, options));
});

self.addEventListener("message", (event) => {
  if (event.data?.type === "cmux.notification.dismiss") {
    event.waitUntil(closeNotificationsByTags(event.data.tags));
  }
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();

  const data = event.notification.data || {};
  const surfaceId = data.surfaceId;
  const query = new URLSearchParams();
  if (surfaceId) {
    query.set("surface", surfaceId);
    if (typeof data.hostId === "string" && data.hostId) {
      query.set("host", data.hostId);
    }
    if (event.action === "approve") {
      query.set("approve", "1");
      if (typeof data.agent === "string" && data.agent) {
        query.set("agent", data.agent);
      }
    }
  }
  const targetUrl = new URL(query.size > 0 ? `?${query.toString()}` : "./", self.registration.scope)
    .href;

  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((clientList) => {
      for (const client of clientList) {
        if ("focus" in client) {
          if (client.url.startsWith(self.registration.scope)) {
            client.postMessage({
              type: "cmux.notification.clicked",
              action: event.action,
              data,
            });
            return client.focus();
          }
        }
      }
      if (self.clients.openWindow) {
        return self.clients.openWindow(targetUrl);
      }
    }),
  );
});
