// With it the page can be installed. It keeps nothing: the page shows what is true now, and behind Cloudflare
// Access an answer that was kept would go around the sign-in.
self.addEventListener('install', function () {
    self.skipWaiting();
});
self.addEventListener('activate', function (event) {
    event.waitUntil(self.clients.claim());
});
self.addEventListener('fetch', function (event) {
    event.respondWith(fetch(event.request));
});
