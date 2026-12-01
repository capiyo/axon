import { getMessaging, getToken, isSupported, onMessage } from "firebase/messaging";
import { app } from "./firebase";

let registeredBrowserPushToken: string | null = null;
export function getRegisteredBrowserPushToken(): string | null {
  return registeredBrowserPushToken;
}

export async function registerForBrowserPush(
  onForegroundMessage: (payload: unknown) => void
): Promise<string | null> {
  if (!app || typeof window === "undefined" || !("serviceWorker" in navigator)) return null;
  if (!(await isSupported())) return null;
  const vapidKey = import.meta.env.VITE_FIREBASE_VAPID_KEY as string | undefined;
  if (!vapidKey) return null;
  let permission = Notification.permission;
  if (permission === "default") permission = await Notification.requestPermission();
  if (permission !== "granted") return null;

  const registration = await navigator.serviceWorker.register("/firebase-messaging-sw.js");
  const messaging = getMessaging(app);
  const token = await getToken(messaging, { vapidKey, serviceWorkerRegistration: registration });
  registeredBrowserPushToken = token || null;
  onMessage(messaging, onForegroundMessage);
  return registeredBrowserPushToken;
}
