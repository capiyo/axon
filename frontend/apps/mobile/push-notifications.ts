import * as Device from "expo-device";
import * as Notifications from "expo-notifications";
import Constants from "expo-constants";
import { Platform } from "react-native";

Notifications.setNotificationHandler({
  handleNotification: async () => ({
    shouldShowAlert: true,
    shouldPlaySound: true,
    shouldSetBadge: true
  })
});

export type AxonPushRegistration = {
  token: string;
  platform: "android" | "ios";
};

/**
 * Requests permission and obtains an Expo push token backed by the configured
 * Firebase/FCM project. The caller should submit this token to Axon's
 * authenticated device-registration endpoint when that endpoint is enabled.
 */
export async function registerForPushNotifications(): Promise<AxonPushRegistration | null> {
  if (!Device.isDevice) return null;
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

  const projectId =
    Constants.easConfig?.projectId ??
    Constants.expoConfig?.extra?.eas?.projectId;
  if (!projectId) throw new Error("Set the Expo EAS projectId before requesting a push token.");
  const token = (await Notifications.getExpoPushTokenAsync({ projectId })).data;
  return { token, platform: Platform.OS === "ios" ? "ios" : "android" };
}
