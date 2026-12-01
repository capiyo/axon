import AsyncStorage from "@react-native-async-storage/async-storage";
import { getApp, getApps, initializeApp } from "firebase/app";
import * as FirebaseAuth from "firebase/auth";
import { getAuth, initializeAuth } from "firebase/auth";
import { getStorage } from "firebase/storage";
import { Platform } from "react-native";

const ios = Platform.OS === "ios";
const config = {
  apiKey: ios
    ? process.env.EXPO_PUBLIC_FIREBASE_IOS_API_KEY
    : process.env.EXPO_PUBLIC_FIREBASE_API_KEY,
  authDomain: process.env.EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN,
  projectId: process.env.EXPO_PUBLIC_FIREBASE_PROJECT_ID,
  storageBucket: process.env.EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET,
  messagingSenderId: process.env.EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID,
  appId: ios
    ? process.env.EXPO_PUBLIC_FIREBASE_IOS_APP_ID
    : process.env.EXPO_PUBLIC_FIREBASE_APP_ID
};

export const firebaseConfigured = Object.values(config).every(
  value => typeof value === "string" && value.length > 0
);
export const app = firebaseConfigured
  ? (getApps().length ? getApp() : initializeApp(config))
  : null;

const getReactNativePersistence = (FirebaseAuth as unknown as {
  getReactNativePersistence: (
    storage: typeof AsyncStorage
  ) => NonNullable<Parameters<typeof initializeAuth>[1]>["persistence"];
}).getReactNativePersistence;

function createAuth() {
  if (!app) return null;
  try {
    return initializeAuth(app, {
      persistence: getReactNativePersistence(AsyncStorage)
    });
  } catch {
    return getAuth(app);
  }
}

export const auth = createAuth();
export const storage = app ? getStorage(app) : null;
