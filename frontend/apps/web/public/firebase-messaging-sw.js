importScripts("https://www.gstatic.com/firebasejs/11.10.0/firebase-app-compat.js");
importScripts("https://www.gstatic.com/firebasejs/11.10.0/firebase-messaging-compat.js");

// Public Firebase web-app configuration for the temporarily shared Funspot project.
// Keep private service-account keys and signing material out of this file.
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
  const title = payload.notification?.title || payload.data?.title || "Axon notification";
  const body = payload.notification?.body || payload.data?.body || "";
  self.registration.showNotification(title, {
    body,
    icon: "/favicon.svg",
    data: payload.data || {}
  });
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  event.waitUntil(clients.matchAll({ type: "window" }).then(clientList => {
    if (clientList.length) return clientList[0].focus();
    return clients.openWindow("/");
  }));
});
