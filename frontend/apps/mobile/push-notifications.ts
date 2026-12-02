import * as Device from "expo-device";
import * as Notifications from "expo-notifications";
import messaging from "@react-native-firebase/messaging";
import { Platform } from "react-native";

Notifications.setNotificationHandler({
  handleNotification: async () => ({
    shouldShowAlert: true,
    shouldPlaySound: true,
    shouldSetBadge: true
  })
});

export type FutureDevicePushToken = {
  token: string;
  platform: "android" | "ios";
};

async function requestNativePermission(): Promise<boolean> {
  if (Platform.OS === "android") {
    let permission = await Notifications.getPermissionsAsync();
    if (!permission.granted) {
      permission = await Notifications.requestPermissionsAsync();
    }
    if (!permission.granted) return false;

    await Notifications.setNotificationChannelAsync("default", {
      name: "Future notifications",
      importance: Notifications.AndroidImportance.MAX,
      vibrationPattern: [0, 250, 250, 250],
      lightColor: "#9DE4B0"
    });
    return true;
  }

  const status = await messaging().requestPermission();
  // React Native Firebase AuthorizationStatus: AUTHORIZED=1, PROVISIONAL=2.
  return status === 1 || status === 2;
}

/** Obtain a Firebase registration token on both Android and iOS. */
export async function registerForPushNotifications(): Promise<FutureDevicePushToken | null> {
  if (!Device.isDevice || Platform.OS === "web") return null;
  try {
    if (!(await requestNativePermission())) return null;
    await messaging().registerDeviceForRemoteMessages();
    const token = await messaging().getToken();
    if (!token) return null;
    return {
      token,
      platform: Platform.OS === "ios" ? "ios" : "android"
    };
  } catch (error) {
    if (__DEV__) console.warn("[Future] Firebase Messaging registration failed", error);
    return null;
  }
}

/** Resolve the current FCM token for authenticated sign-out cleanup. */
export async function getCurrentDevicePushToken(): Promise<FutureDevicePushToken | null> {
  if (!Device.isDevice || Platform.OS === "web") return null;
  try {
    const token = await messaging().getToken();
    if (!token) return null;
    return {
      token,
      platform: Platform.OS === "ios" ? "ios" : "android"
    };
  } catch {
    return null;
  }
}

/** Re-register the new FCM token whenever Firebase rotates it. */
export function onFcmTokenRefresh(callback: (token: string) => void): () => void {
  if (Platform.OS === "web") return () => undefined;
  try {
    return messaging().onTokenRefresh(callback);
  } catch {
    return () => undefined;
  }
}

/** Refresh in-app notification state and display a local banner while foregrounded. */
export function onForegroundFcmMessage(callback: () => void): () => void {
  if (Platform.OS === "web") return () => undefined;
  try {
    return messaging().onMessage(async remoteMessage => {
      const title = remoteMessage.notification?.title ?? "Future notification";
      const body = remoteMessage.notification?.body ?? "";
      await Notifications.scheduleNotificationAsync({
        content: {
          title,
          body,
          data: remoteMessage.data ?? {}
        },
        trigger: null
      }).catch(() => undefined);
      callback();
    });
  } catch {
    return () => undefined;
  }
}

/** Bring the notification inbox forward when a background FCM notification is tapped. */
export function onFcmNotificationOpened(callback: () => void): () => void {
  if (Platform.OS === "web") return () => undefined;
  try {
    const unsubscribe = messaging().onNotificationOpenedApp(() => callback());
    void messaging()
      .getInitialNotification()
      .then(message => {
        if (message) callback();
      })
      .catch(() => undefined);
    return unsubscribe;
  } catch {
    return () => undefined;
  }
}
