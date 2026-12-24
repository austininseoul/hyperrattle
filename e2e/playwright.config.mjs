import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  testMatch: "studio.spec.mjs",
  outputDir: ".out/test-results",
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 90_000,
  expect: { timeout: 10_000 },
  reporter: [["list"]],
  use: {
    browserName: "chromium",
    headless: true,
    baseURL: process.env.STUDIO_URL,
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 1,
    acceptDownloads: true,
    actionTimeout: 10_000,
    screenshot: "only-on-failure",
    // Chromium refuses software WebGL without this flag, and the test machines have no GPU.
    launchOptions: { args: ["--enable-unsafe-swiftshader"] },
  },
});
