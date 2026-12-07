/**
 * Workspace-level Metro entry shim for the Future mobile app.
 *
 * Expo SDK 52 detects the frontend/ workspace as Metro's project root during
 * the Gradle export:embed task. React Native Gradle passes the app-local
 * entry as ./index.js, which Metro then resolves from frontend/. Keep this
 * shim at that exact workspace-relative path and delegate to the real mobile
 * entry point. The real app and its dependencies remain in apps/mobile.
 */
import "./apps/mobile/index";
