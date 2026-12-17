import fs from "node:fs";
import { defineConfig, devices } from "@playwright/test";

const localChromePath = "/usr/bin/google-chrome";
const useLocalChrome =
  !process.env.CI && fs.existsSync(localChromePath);

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  expect: {
    timeout: 10_000,
  },
  fullyParallel: false,
  retries: process.env.CI ? 1 : 0,
  reporter: [["list"]],
  use: {
    baseURL: process.env.PLAYWRIGHT_BASE_URL || "http://127.0.0.1:8081",
    trace: "retain-on-failure",
  },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        ...(useLocalChrome
          ? {
              launchOptions: {
                executablePath: localChromePath,
              },
            }
          : {}),
      },
    },
  ],
});
