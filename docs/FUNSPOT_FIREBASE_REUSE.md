# Temporary Funspot Firebase reuse

Axon temporarily reuses the existing Funspot Firebase project for authentication,
Storage, and Firebase Cloud Messaging. Axon remains a separate application and
its backend/data model remain independent.

- Project: `funzy-d56d7`
- Auth domain: `funzy-d56d7.firebaseapp.com`
- Storage bucket: `funzy-d56d7.firebasestorage.app`
- Messaging sender ID: `661929781606`
- Android registration: `com.tech.Funzy`
- Android app ID: `1:661929781606:android:56a13272d99e6865f780a7`
- Web app ID: `1:661929781606:web:3f306a659ae64ac7f780a7`
- iOS bundle ID registered in the existing Flutter options: `com.futa.clasha`
- iOS Firebase app ID: `1:661929781606:ios:f5a7aa65f4440bfcf780a7`

## Identity flow

The clients use Firebase Authentication with Google as the sign-in provider.
The Google OAuth ID token is exchanged with Firebase Auth; only the resulting
Firebase ID token is sent to Axon's API. The Rust API verifies the Firebase
signature, issuer, audience, expiry, and UID against the configured Firebase
project before provisioning a Firebase-scoped identity in MongoDB.

Enable the Google provider in Firebase Authentication. For mobile, configure
the existing platform OAuth client IDs in the Expo environment. The Android
OAuth client ID available in the Funspot Android registration is included. The
iOS OAuth client ID was not present in the checked-in Funspot configuration;
provide it from Firebase/Google Cloud before enabling iOS Google sign-in.

## Client configuration

The Android package name must match the Firebase Android registration, so the
temporary package is `com.tech.Funzy`. The existing Firebase Android
`google-services.json` is copied into the mobile app. The iOS bundle identifier
uses the existing registered bundle ID. This temporary reuse means Axon and
Funspot cannot be installed side-by-side under distinct package IDs.

Firebase client API keys and app IDs are public client configuration, not
service-account credentials. Restrict the API key to the required APIs and
application origins. Never commit service-account JSON, private keys, signing
keystores, or OAuth client secrets.

## Storage

Profile photos are uploaded to:
`users/{firebaseUid}/profile/avatar-{timestamp}-{filename}`.
Workspace files are uploaded to:
`users/{firebaseUid}/workspaces/{workspaceId}/uploads/{timestamp}-{filename}`.

This path convention is not an authorization boundary. Firebase Storage rules
must enforce authenticated UID ownership and workspace membership. Axon's
MongoDB remains authoritative for workspaces, permissions, and application
data. No MongoDB URI or credentials are placed in Firebase.

## Notifications

Mobile registration obtains the native FCM device token after OS permission.
Web registration obtains a Firebase Messaging token using the VAPID public key
and the background service worker. Token persistence and server-side FCM
delivery must use authenticated Axon API routes and server-side credentials;
never place an FCM service-account key in either client.

## Future separation

When Axon receives its own Firebase project, replace Firebase environment
values, Android/iOS/web registrations, OAuth client IDs, Storage rules, VAPID
key, and FCM server credentials. Keep MongoDB, workspace IDs, and Axon's storage
interfaces independent. Firebase UIDs are project-scoped and require an
explicit identity migration if they must remain linked across projects.
