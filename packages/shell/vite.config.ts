import { defineConfig } from "vite";

export default defineConfig({
  build: {
    manifest: true,
    modulePreload: false,
  },
  server: {
    fs: {
      allow: ["../.."],
    },
  },
});
