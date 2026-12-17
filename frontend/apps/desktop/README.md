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

## Windows installer build (repository workflow)

From the Future repository root in PowerShell:

```powershell
.\build-future-exe.ps1
```

The script requires drive `D:`, verifies that the checkout is on `master` and has no uncommitted changes, fast-forwards from `origin/master`, installs the frontend workspace from the committed `frontend/package-lock.json` with `npm ci`, regenerates the Future desktop icons, and creates the Windows NSIS installer. npm downloads/cache, Cargo registry and Git downloads/cache, and temporary build files are redirected to `D:\\Future-build-cache\\`. The repository, `node_modules`, and installer output are also on `D:` when the repository is checked out at `D:\\Projects\\Future`. It does not change dependency versions or rewrite the lockfile. The installer is written to `frontend/apps/desktop/src-tauri/target/release/bundle/nsis/`.

Manual commands, from the Future repository root:

```powershell
git pull --ff-only origin master
npm.cmd --prefix frontend ci
npm.cmd --prefix frontend/apps/desktop run icons
npm.cmd --prefix frontend/apps/desktop exec -- tauri build --bundles nsis
```

## Security and data

The client sends Firebase ID tokens to the hosted Future API, where Firebase token verification and MongoDB-backed workspace membership authorization are enforced. The desktop cache encryption key is held by the operating system credential store and is not exposed to the webview's local storage or IndexedDB.

The desktop package does not embed a local API with process-local storage. It therefore cannot silently create a separate, non-durable desktop data store. Network access to the hosted API and Firebase is required for sign-in and workspace operations.
