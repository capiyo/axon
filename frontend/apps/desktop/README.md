# Future Desktop

Future Desktop is the native desktop client, built with Tauri 2 (Rust host) and the shared React/Vite workspace. It uses the same authenticated Future API and Firebase identity as Future Web; it does not start a second in-memory backend.

## Development

Prerequisites: Node.js 20+, Rust stable, and the platform's Tauri prerequisites.

```sh
cd frontend/apps/desktop
npm install
npm run dev
```

The desktop Vite mode loads `.env.desktop` and targets the hosted Future API. Firebase web configuration must also be supplied through the normal `VITE_FIREBASE_*` build environment.

## Build installers

```sh
cd frontend/apps/desktop
npm install
npm run build
```

Tauri produces native bundles for the build host. Windows builds require the Microsoft C++ Build Tools and WebView2; macOS builds require Xcode command-line tools; Linux builds require the Tauri WebKitGTK system dependencies.

## Security and data

The client sends Firebase ID tokens to the hosted Future API, where Firebase token verification and MongoDB-backed workspace membership authorization are enforced. The desktop cache encryption key is held by the operating system credential store and is not exposed to the webview's local storage or IndexedDB.

The desktop package does not embed a local API with process-local storage. It therefore cannot silently create a separate, non-durable desktop data store. Network access to the hosted API and Firebase is required for sign-in and workspace operations.
