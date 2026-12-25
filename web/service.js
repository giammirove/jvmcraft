// Between the page and the network. It adds the headers without which a browser has no shared memory, as GitHub Pages can't
// send them. It keeps the class library, and answers with the files of the game, which page.js has stored.
'use strict';

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

async function library(name, request) {
  const cache = await caches.open(name);
  let found = await cache.match(request);
  if (!found) {
    found = await fetch(request);
    if (!found.ok) return found;
    await cache.put(request, found.clone());
  }
  return new Response(found.body.pipeThrough(new DecompressionStream('gzip')));
}

async function answer(request) {
  const path = new URL(request.url).pathname.slice(new URL(self.registration.scope).pathname.length);
  const [directory] = path.split('/');
  if (directory === 'game') return await (await caches.open('jvmcraft-game')).match(request) ?? new Response(null, { status: 404 });
  if (/^library-\w+$/.test(directory)) return library('jvmcraft-' + directory, request);
  // The browser asks whether its copy is still the current one, as the parts of the program have to fit together.
  return fetch(request.url, { cache: 'no-cache' });
}

self.addEventListener('fetch', (event) => {
  if (!event.request.url.startsWith(self.registration.scope)) return;
  event.respondWith(answer(event.request).then((response) => {
    const headers = new Headers(response.headers);
    headers.set('Cross-Origin-Opener-Policy', 'same-origin');
    headers.set('Cross-Origin-Embedder-Policy', 'require-corp');
    return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
  }));
});
