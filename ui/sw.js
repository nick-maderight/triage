const VERSION = 'triage-shell-v40';
const SHELL = [
  '/',
  '/style.css',
  '/app.js',
  '/marked.js',
  '/manifest.webmanifest',
  '/apple-touch-icon.png',
  '/fonts/Geist-Variable.woff2',
  '/fonts/GeistMono-Variable.woff2',
];

self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(VERSION).then((cache) => cache.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    (async () => {
      const keys = await caches.keys();
      await Promise.all(keys.filter((key) => key !== VERSION).map((key) => caches.delete(key)));
      await self.clients.claim();
      const clients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      for (const client of clients) {
        try {
          client.postMessage({ type: 'triage-shell-ping' });
        } catch {}
      }
    })(),
  );
});

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== 'GET' || url.origin !== self.location.origin || url.pathname.startsWith('/v1/')) return;

  // Network-first: a deploy shows up on the first load, the cache only serves offline.
  const update = caches.open(VERSION).then((cache) =>
    fetch(e.request)
      .then((response) => {
        if (response.ok) {
          e.waitUntil(
            cache.put(e.request, response.clone()).catch((error) => {
              console.error('service worker cache write failed', error);
            }),
          );
        }
        return response;
      })
      .catch(() => cache.match(e.request).then((cached) => cached || Response.error()))
  );
  e.respondWith(update);
});
