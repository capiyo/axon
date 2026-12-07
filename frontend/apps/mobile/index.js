import { registerRootComponent } from "expo";
import App from "./App";

// Keep the entrypoint inside the mobile workspace. Expo SDK 52's monorepo
// Metro root is the frontend workspace, so avoid the old relative
// node_modules/expo/AppEntry.js entrypoint.
registerRootComponent(App);
