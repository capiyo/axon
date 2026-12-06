# Frontend

The frontend is the client layer. It owns presentation, interaction state, accessibility, and device-specific behavior. It does not own authentication policy, workspace authorization, task lifecycle rules, persistence authority, provider credentials, or agent execution.

## Applications

- `apps/web`: React + TypeScript + Vite browser application.
- `apps/mobile`: React Native + Expo application for Android and iOS.
- `apps/desktop`: Tauri shell that loads the shared React web frontend.
- `packages/cache`: shared TanStack Query client policy, canonical query keys, serialization, and cache security rules.
- `packages/contracts`: shared TypeScript API payload types consumed by both clients.

The frontend is an npm workspace. Install dependencies once from `frontend/` so the shared cache package resolves the same TanStack Query runtime across web, mobile and desktop:

```sh
cd frontend
npm install
```

## Web

```sh
cd frontend
npm run dev --workspace @future/web
npm run build --workspace @future/web
npm run test:cache --workspace @future/web
```

The Vite development server proxies `/api` and `/health` to the local Axum API at `127.0.0.1:8080`.

## Mobile

```sh
cd frontend
npm run start --workspace @future/mobile
npm run typecheck --workspace @future/mobile
```

Set `EXPO_PUBLIC_FUTURE_API_URL` to an address reachable from the device. On a physical phone, `127.0.0.1` points to the phone itself, not the development computer. Configure the computer's reachable LAN address for local device testing.

## Desktop

```sh
cd frontend
npm run build --workspace @future/desktop
```

Desktop uses the same React web application and shared query client. The Tauri runtime encrypts its IndexedDB snapshot with AES-GCM using a random 256-bit key held in the OS credential store (macOS Keychain, Windows Credential Manager, or Linux Secret Service). If the OS credential store or Web Crypto is unavailable, it falls back to memory-only cache persistence; it never writes a plaintext snapshot.

## Contract rule

Do not define parallel copies of Workspace, Agent, Artifact, Task, TaskStatus, or Health in individual applications. Import these from `packages/contracts/src`. When an API payload changes, update the versioned protocol schema, shared types, both affected clients, and tests together.

Both clients call the same authenticated Future API. Firebase ID tokens are sent to the backend; MongoDB is the authoritative persistence layer. Provider execution depends on server-side provider configuration and approval, not client-side credentials. See [the backend guide](../backend/axum/README.md) and [deployment guide](../docs/RENDER_DEPLOYMENT.md) for the current operational boundaries.
