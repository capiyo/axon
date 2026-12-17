import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  // Native-only modules are guarded by the runtime platform checks and must
  // never be traversed by the browser/desktop bundle. React Native's entry
  // point contains Flow-only syntax (for example "import typeof") that Vite
  // cannot parse. Keep the native package external to the web build.
  build: {
    rollupOptions: {
      external: id => id === "react-native" || id.startsWith("react-native/"),
    },
  },
  optimizeDeps: {
    exclude: ["react-native"],
  },
  server: {
    proxy: {
      "/api": { target: "http://127.0.0.1:8080", changeOrigin: true },
      "/health": { target: "http://127.0.0.1:8080", changeOrigin: true }
    }
  }
});
