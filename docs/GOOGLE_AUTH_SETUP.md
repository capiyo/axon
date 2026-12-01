# Google Sign-In Setup

Axon uses Google Identity Services directly. The browser receives a Google ID token and sends it to the Axon API as a bearer token. The API validates the RS256 signature using Google's JWKS, checks issuer, audience, expiry and verified email, then provisions the Axon user and personal workspace. Firebase Authentication is not used by the current implementation.

## Google Cloud configuration

Create a Google Cloud project and configure the OAuth consent screen. Create OAuth 2.0 client IDs for each platform:

- **Web application:** add the deployed web origin (for Render's blueprint, `https://axon.onrender.com`) to Authorized JavaScript origins.
- **Android application:** use the package/application ID configured in the mobile app and the SHA-1 fingerprints for debug and release signing certificates.
- **iOS application:** use the bundle identifier configured in the mobile app.

Do not create Firebase Authentication providers or service accounts for this sign-in flow.

## Web environment

Set in the Render static site's build environment (or `frontend/apps/web/.env.local` locally):

```dotenv
VITE_GOOGLE_CLIENT_ID=your-web-client-id.apps.googleusercontent.com
VITE_AXON_API_URL=https://axon-api.onrender.com
```

The web client loads Google Identity Services, renders the Google sign-in button, stores the returned ID token in session storage, and sends it to the API using the Authorization bearer header. The token is not an Axon password.

## Mobile environment

Set in `frontend/apps/mobile/.env`:

```dotenv
EXPO_PUBLIC_AXON_API_URL=https://axon-api.onrender.com
EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID=your-web-client-id.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID=your-android-client-id.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID=your-ios-client-id.apps.googleusercontent.com
```

Use the actual package and bundle identifiers from the Expo app configuration. Test both development and release signing fingerprints on real Android devices.

## API environment

Configure every OAuth client ID whose ID tokens the API should accept:

```dotenv
GOOGLE_OAUTH_CLIENT_IDS=your-web-client-id.apps.googleusercontent.com,your-android-client-id.apps.googleusercontent.com,your-ios-client-id.apps.googleusercontent.com
AXON_ALLOWED_ORIGINS=https://axon.onrender.com
AXON_ENABLE_SIMULATOR=false
```

The API fetches Google's signing keys from `https://www.googleapis.com/oauth2/v3/certs`, validates RS256 signatures, issuer, audience, expiry and `email_verified`, then uses Google's immutable `sub` as the external identity key.

## Session validation and expiry

Both web and mobile clients validate a Google ID token with `GET /api/v1/auth/session` before opening the workspace or restoring a saved session. This endpoint is protected by the same bearer-token middleware as the rest of the API and returns the Axon user ID, email, and personal workspace ID only after Google verification and MongoDB identity provisioning succeed.

- Web stores the short-lived Google ID token in session storage for the current browser tab.
- Mobile stores the token in the platform secure store.
- A rejected or expired token clears the local session and returns the user to **Continue with Google**.
- The API does not accept a client-decoded JWT as proof of identity; every protected request is independently verified by the backend.


## Existing accounts

Legacy Firebase-provider rows, if any, must not be automatically linked to Google accounts by display name or an unverified email. Any migration of existing identities requires an explicit, verified account-link flow.
