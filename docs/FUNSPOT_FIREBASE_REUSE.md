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

See [FIREBASE_ENVIRONMENT.md](./FIREBASE_ENVIRONMENT.md) for the exact client
environment variable names, known registration values, and console setup
checklist. The Web Push VAPID public key is configured in the web environment
example. The iOS Google OAuth client ID remains a console-supplied value and is
not guessed.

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

The repository now includes `storage.rules` and `firebase.json`. The rules
restrict profile and workspace objects to the authenticated Firebase UID,
validate profile image types, cap profile images at 5 MiB and workspace files
at 50 MiB, and deny all unlisted paths. Deploy them to the shared project with
`firebase deploy --only storage --project funzy-d56d7` after reviewing the
impact on existing Funspot objects.

Firebase Storage rules cannot query Axon's MongoDB membership records. These
rules therefore provide per-UID isolation, not shared-workspace membership
authorization. A user can only access objects under their own UID prefix;
shared workspace file access needs a backend-mediated authorization/download
flow before it is enabled. Axon's MongoDB remains authoritative for workspaces,
permissions, and application data. No MongoDB URI or credentials are placed
in Firebase.

## Notifications

Web registration obtains a Firebase Messaging registration token using the
VAPID public key and background service worker. Android currently obtains its
native device token through Expo Notifications and persists it in MongoDB via
the authenticated registration route. The iOS implementation currently obtains
an APNs device token, not an FCM registration token. Therefore, iOS delivery
must not be attempted through the FCM HTTP v1 `message.token` field until the
native Firebase Messaging registration-token API is integrated, or a separate
APNs provider sender is implemented.

The backend now includes an FCM HTTP v1 sender in
`backend/axum/src/firebase_messaging.rs`, loads it from the server-only
`FIREBASE_SERVICE_ACCOUNT_JSON` secret, caches OAuth access tokens, and
supports push fan-out from Explore notification events. Notification records
are persisted in MongoDB before delivery. The authenticated MongoDB device
registry is the source of recipient tokens. Delivery failures are logged and
do not roll back the in-app notification.

Task assignment, submission, lifecycle transitions and new chat messages now
create MongoDB notifications and attempt FCM delivery. Workspace membership and
other workspace-wide events still need notification hooks. Explore comments,
replies, reactions, follows and reports also create and fan out notifications. The sender must use server-only credentials stored in
deployment secrets; never place service-account JSON or private keys in either
client or the repository.

## Future separation

When Axon receives its own Firebase project, replace Firebase environment
values, Android/iOS/web registrations, OAuth client IDs, Storage rules, VAPID
key, and messaging credentials. Keep MongoDB, workspace IDs, and Axon's storage
interfaces independent. Firebase UIDs are project-scoped and require an
explicit identity migration if they must remain linked across projects.
