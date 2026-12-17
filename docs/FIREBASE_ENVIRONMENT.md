# Firebase environment wiring (temporary Funspot project)

Future currently reuses Firebase project `funzy-d56d7`. Keep the Firebase client configuration separate from MongoDB and all server secrets.

## Web app (`frontend/apps/web/.env`)

```dotenv
VITE_FIREBASE_API_KEY=AIzaSyCWMGz6AIRXgu7GVZiJWlkvO6tVZADf5tY
VITE_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
VITE_FIREBASE_PROJECT_ID=funzy-d56d7
VITE_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
VITE_FIREBASE_MESSAGING_SENDER_ID=661929781606
VITE_FIREBASE_APP_ID=1:661929781606:web:3f306a659ae64ac7f780a7
VITE_FIREBASE_VAPID_KEY=BIvcsdfnoQ07A2PAEiXvHfjLPOfyga-fiPB-JLJfdr7NbXxwWJMr6fNT-71RzUVP-WZcL76W_sN137Fs9wMhi90
VITE_FUTURE_API_URL=<deployed Future API URL>
```

The browser app uses Firebase `GoogleAuthProvider` and does not need a separate Vite OAuth client ID. The Tauri desktop app uses Google's installed-app OAuth flow (system browser, loopback callback, PKCE) and requires `VITE_GOOGLE_DESKTOP_CLIENT_ID`, set to a Google Cloud OAuth 2.0 client ID whose application type is **Desktop app** in the desktop build environment (or `frontend/apps/web/.env` for local builds). Do not use the Web, Android, or iOS client ID here; no client secret is required or should be shipped. The returned Google ID token is exchanged with Firebase using `signInWithCredential`, so Future API requests continue to use Firebase ID tokens. Expo's native Google auth flow uses `EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID` as its web client and `EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID` for iOS; both are blank in the current mobile environment template and must be obtained from Google Cloud Console.

## Android app (`frontend/apps/mobile/.env`)

```dotenv
EXPO_PUBLIC_FIREBASE_API_KEY=AIzaSyAJx50VfAYcAa_C-9OxFaXNb_UYBYWv3BM
EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
EXPO_PUBLIC_FIREBASE_PROJECT_ID=funzy-d56d7
EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID=661929781606
EXPO_PUBLIC_FIREBASE_APP_ID=1:661929781606:android:56a13272d99e6865f780a7
EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID=661929781606-c3lj4r1ufg1350tdd8vsdlemois1j1cb.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID=<obtain the Web OAuth 2.0 client ID from Google Cloud Console>
EXPO_PUBLIC_FUTURE_API_URL=<deployed Future API URL>
```

The checked-in `google-services.json` is the Android registration for package `com.tech.Funzy`. Its registered Google OAuth signing-certificate SHA-1 is `EA:90:28:17:BC:3F:CE:13:9E:35:8F:08:DD:01:EA:3F:FB:53:AE:10`. Keep that package ID unchanged while using this Firebase registration, and verify the EAS release keystore reports the same SHA-1 before producing a release build; do not assume a local debug key matches.

## iOS app

The iOS Firebase registration is `com.futa.clasha`, app ID `1:661929781606:ios:f5a7aa65f4440bfcf780a7`. The iOS API key and app ID are already present in the mobile `.env.example`; the Google iOS OAuth client ID is still blank and must be obtained from Google Cloud Console. Do not copy the Android or Web OAuth client IDs into the iOS slot.

Set these Expo variables after retrieving the iOS registration values:

- `EXPO_PUBLIC_FIREBASE_IOS_API_KEY`
- `EXPO_PUBLIC_FIREBASE_IOS_APP_ID`
- `EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID`

The checked-in `GoogleService-Info.plist` and `ios.googleServicesFile` use the matching `com.futa.clasha` Firebase registration values listed above. The native Firebase Messaging module now obtains FCM registration tokens on iOS and Android. The Google iOS OAuth client ID is still separate and must be obtained from Google Cloud Console before enabling iOS Google sign-in.

## Backend

- `FIREBASE_PROJECT_ID=funzy-d56d7` is required for Firebase ID-token verification.
- `FIREBASE_SERVICE_ACCOUNT_JSON` optionally enables the server-side FCM HTTP v1 sender. Alternatively, set `FIREBASE_CLIENT_EMAIL` and `FIREBASE_PRIVATE_KEY` separately; `FIREBASE_PROJECT_ID` is already required, and `FIREBASE_TOKEN_URI` is optional. Set every credential only in the backend deployment secret store. Grant the service account Firebase Cloud Messaging API send permission. Never add private keys to frontend environment files or the repository.
- MongoDB connection settings remain separate and continue to be Future's authoritative application persistence.

## Important push-delivery caveat

The web client obtains a Firebase Messaging registration token with the VAPID key. Native Android and iOS clients use React Native Firebase Messaging to obtain FCM registration tokens, and token rotations are re-registered with Future's API. The backend includes an FCM HTTP v1 sender and MongoDB-backed notification persistence/fan-out for Explore, task and chat events when service-account credentials are configured (`FIREBASE_SERVICE_ACCOUNT_JSON` or `FIREBASE_CLIENT_EMAIL` plus `FIREBASE_PRIVATE_KEY`). Raw APNs tokens are not accepted as FCM registration tokens; iOS uses the FCM token returned by the native Firebase Messaging SDK.

## Console checklist

1. In Firebase Authentication, enable Google as a sign-in provider.
2. Add the production web origin to Firebase Authentication's authorized domains.
3. Confirm Firebase Storage rules are reviewed and deployed to `funzy-d56d7`; repository presence alone does not deploy them.
4. In Cloud Messaging, configure the Web Push certificate (VAPID) and APNs credentials for the iOS app.
5. In Google Cloud Console, verify the Android, iOS, and Web OAuth client IDs and allowed package/bundle IDs.
6. Keep service-account keys and OAuth client secrets in server/deployment secret storage only.
