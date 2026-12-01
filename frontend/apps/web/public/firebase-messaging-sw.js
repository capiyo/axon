importScripts("https://www.gstatic.com/firebasejs/11.10.0/firebase-app-compat.js");
importScripts("https://www.gstatic.com/firebasejs/11.10.0/firebase-messaging-compat.js");

firebase.initializeApp({
  apiKey: "AIzaSyCWMGz6AIRXgu7GVZiJWlkvO6tVZADf5tY",
  authDomain: "funzy-d56d7.firebaseapp.com",
  projectId: "funzy-d56d7",
  storageBucket: "funzy-d56d7.firebasestorage.app",
  messagingSenderId: "661929781606",
  appId: "1:661929781606:web:3f306a659ae64ac7f780a7"
});

const messaging = firebase.messaging();
messaging.onBackgroundMessage(payload => {
  // FCM automatically displays notification payloads while the page is in
  // the background. Only render data-only messages here to avoid duplicates.
  if (payload.notification) return;
  const title = payload.data?.title || "Axon notification";
  const body = payload.data?.body || "";
  self.registration.showNotification(title, {
    body,
    icon: "/favicon.svg",
    data: payload.data || {}
  });
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  const requestedPath = event.notification.data?.url;
  let target = "/";
  if (typeof requestedPath === "string") {
    try {
      const candidate = new URL(requestedPath, self.location.origin);
      if (candidate.origin === self.location.origin) target = candidate.href;
    } catch {
      // Invalid notification destinations safely fall back to the app root.
    }
  }
  event.waitUntil((async () => {
    const windows = await clients.matchAll({ type: "window", includeUncontrolled: true });
    for (const client of windows) {
      if ("focus" in client) {
        if ("navigate" in client) await client.navigate(target);
        return client.focus();
      }
    }
    return clients.openWindow(target);
  })());
});
