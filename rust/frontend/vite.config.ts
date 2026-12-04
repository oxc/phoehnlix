import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In development, run the Rust app with public_url = "http://localhost:5173" and
// app_listen = "127.0.0.1:8080"; the dev server forwards /api to it.
export default defineConfig({
  plugins: [react()],
  server: {
    proxy: { "/api": "http://127.0.0.1:8080" },
  },
});
