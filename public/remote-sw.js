/**
 * Avisos de trex con la app cerrada (ver `crates/trex-core/src/push.rs`). No guarda nada ni toca la red: la app
 * se pide siempre al equipo.
 */
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", event => event.waitUntil(self.clients.claim()));

self.addEventListener("push", event => {
  let notice = {};
  try { notice = event.data.json(); } catch { /* se enseña igualmente: el sistema exige que se vea algo */ }
  event.waitUntil(self.registration.showNotification(notice.title || "trex", {
    body: notice.body || "", tag: notice.session || "trex", data: { session: notice.session || null },
    icon: "/remote-icon-192.png", badge: "/remote-icon-192.png",
  }));
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  const session = event.notification.data?.session;
  event.waitUntil((async () => {
    const [page] = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    if (!page) return self.clients.openWindow(session ? `/#chat=${encodeURIComponent(session)}` : "/");
    await page.focus();
    page.postMessage({ open: session });
  })());
});
