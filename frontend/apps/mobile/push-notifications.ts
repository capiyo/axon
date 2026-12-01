import * as Device from "expo-device";
import * as Notifications from "expo-notifications";
import { Platform } from "react-native";

Notifications.setNotificationHandler({
  handleNotification: async () => ({
    shouldShowAlert: true,
    shouldPlaySound: true,
    shouldSetBadge: true
  })
});

export type AxonDevicePushToken = {
  token: string;
  platform: "android" | "ios";
};

export async function registerForPushNotifications(): Promise<AxonDevicePushToken | null> {
  if (!Device.isDevice || Platform.OS === "web") return null;
  let permission = await Notifications.getPermissionsAsync();
  if (!permission.granted) permission = await Notifications.requestPermissionsAsync();
  if (!permission.granted) return null;

  if (Platform.OS === "android") {
    await Notifications.setNotificationChannelAsync("default", {
      name: "Axon notifications",
      importance: Notifications.AndroidImportance.MAX,
      vibrationPattern: [0, 250, 250, 250],
      lightColor: "#9DE4B0"
    });
  }

  const deviceToken = await Notifications.getDevicePushTokenAsync();
  return {
    token: String(deviceToken.data),
    platform: Platform.OS === "ios" ? "ios" : "android"
  };
}

/** Resolve the current native device token for an authenticated sign-out cleanup. */
export async function getCurrentDevicePushToken(): Promise<AxonDevicePushToken | null> {
  if (!Device.isDevice || Platform.OS === "web") return null;
  try {
    const deviceToken = await Notifications.getDevicePushTokenAsync();
    return {
      token: String(deviceToken.data),
      platform: Platform.OS === "ios" ? "ios" : "android"
    };
  } catch {
    return null;
  }
}
