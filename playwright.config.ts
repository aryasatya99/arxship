import { defineConfig } from "@playwright/test";

// The window in a plain browser, with Tauri's IPC mocked (tests/ui/tauri-mock.ts).
export default defineConfig({
  testDir: "tests/ui",
  timeout: 30_000,
  outputDir: "test-results/ui",
  use: { baseURL: "http://127.0.0.1:5179", viewport: { width: 1280, height: 820 } },
  webServer: {
    command: "npx vite --port 5179 --strictPort --host 127.0.0.1",
    url: "http://127.0.0.1:5179",
    reuseExistingServer: false,
    timeout: 60_000,
  },
});
