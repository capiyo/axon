# Temporary Funspot Firebase reuse

Axon temporarily uses the existing Funspot Firebase project so authentication and
application services do not need to be recreated during the Axon build.

- Firebase project: `funzy-d56d7`
- Auth domain: `funzy-d56d7.firebaseapp.com`
- Storage bucket: `funzy-d56d7.firebasestorage.app`
- Messaging sender ID: `661929781606`
- Android Firebase registration: `com.tech.Funzy`
- Android Firebase app ID: `1:661929781606:android:56a13272d99e6865f780a7`
- Web Firebase app ID: `1:661929781606:web:3f306a659ae64ac7f780a7`

## What is shared

Firebase Authentication, Firebase Storage, and the Firebase Cloud Messaging
project are shared temporarily. Axon continues to own its UI, API, authorization,
workspace model, and data persistence. MongoDB is not a Firebase dependency and
must not be moved into this project.

The Android Firebase registration file is included at
`frontend/apps/mobile/google-services.json`. The Android application ID is
temporarily set to `com.tech.Funzy` because Firebase Android registrations are
bound to their package name. This means the Axon and Funspot Android apps cannot
be installed side-by-side under distinct application IDs until Axon receives its
own Firebase registration.

## Environment

Mobile (`frontend/apps/mobile/.env`):

- `EXPO_PUBLIC_FIREBASE_API_KEY`: Funspot Android Firebase API key
- `EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN`: `funzy-d56d7.firebaseapp.com`
- `EXPO_PUBLIC_FIREBASE_PROJECT_ID`: `funzy-d56d7`
- `EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET`: `funzy-d56d7.firebasestorage.app`
- `EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID`: `661929781606`
- `EXPO_PUBLIC_FIREBASE_APP_ID`: Funspot Android app ID above

Web (`frontend/apps/web/.env`):

- `VITE_FIREBASE_API_KEY`: Funspot web Firebase API key
- `VITE_FIREBASE_AUTH_DOMAIN`: `funzy-d56d7.firebaseapp.com`
- `VITE_FIREBASE_PROJECT_ID`: `funzy-d56d7`
- `VITE_FIREBASE_STORAGE_BUCKET`: `funzy-d56d7.firebasestorage.app`
- `VITE_FIREBASE_MESSAGING_SENDER_ID`: `661929781606`
- `VITE_FIREBASE_APP_ID`: Funspot web app ID above
- `VITE_FIREBASE_VAPID_KEY`: the public Web Push certificate key from Firebase Console

The Firebase web API key and app IDs are client configuration, not service-account
secrets. Restrict the API key to the intended APIs and application origins in
Google Cloud. Never commit service-account JSON, private keys, signing keystores,
or OAuth client secrets.

## Notifications

The mobile adapter requests OS permission and obtains an Expo push token. Before
production delivery, configure the Axon EAS project with an FCM v1 service
account for this Firebase project and add an authenticated backend endpoint that
binds the token to the Firebase UID/device. Do not send push tokens to an
unauthenticated endpoint.

The web service worker handles background Firebase messages. Foreground web
message registration and backend delivery routing remain separate integration
steps; the service worker alone does not create a sender.

## Storage

The web and mobile adapters upload to the user/workspace namespace:

`users/{firebaseUid}/workspaces/{workspaceId}/uploads/{timestamp}-{filename}`

The Firebase Storage rules must enforce authenticated UID ownership and workspace
membership server-side. Client-side path scoping is not an authorization boundary.
Axon's MongoDB remains authoritative for workspace metadata and application data.

## Future separation

When Axon receives its own Firebase project, replace environment configuration,
Android/iOS app registrations, OAuth client IDs, the web service-worker config,
and EAS FCM credentials. Keep the Axon storage adapter interface and MongoDB data
untouched. Migrate Firebase identities deliberately; do not assume UIDs remain
identical across Firebase projects.
