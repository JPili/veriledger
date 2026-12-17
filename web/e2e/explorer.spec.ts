import { expect, test, type Page } from "@playwright/test";

async function assertNoHorizontalOverflow(page: Page) {
  const metrics = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth);
}

test.describe("VeriLedger Explorer E2E", () => {
  test("handles 202 warming_up transition cleanly and hydrates snapshot", async ({
    page,
  }) => {
    const pageErrors: Error[] = [];
    page.on("pageerror", (err) => pageErrors.push(err));

    let intercepted = false;
    await page.route("**/api/snapshot", async (route) => {
      if (!intercepted) {
        intercepted = true;
        await route.fulfill({
          status: 202,
          contentType: "application/json",
          headers: { "Cache-Control": "no-store" },
          body: JSON.stringify({
            status: "warming_up",
            ready: false,
            retry_after_ms: 450,
            phase: "rehydrating",
          }),
        });
        return;
      }
      await route.continue();
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");

    await expect(page.getByTestId("warming-banner")).toBeVisible();
    await expect(page.getByTestId("readiness-chip")).toContainText(
      "202 WARMING UP"
    );

    await expect(page.getByTestId("readiness-chip")).toContainText(
      "API READY",
      { timeout: 10_000 }
    );
    await expect(page.getByTestId("warming-banner")).toBeHidden();
    expect(pageErrors).toHaveLength(0);
  });

  test("desktop (1440x900) end-to-end verification across all 5 operational flows", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");

    await expect(page.getByTestId("readiness-chip")).toContainText("API READY");
    await expect(page.getByTestId("suite-nav")).toBeVisible();
    await expect(
      page.getByTestId("suite-nav").getByRole("link", { name: "ActGuard Console" })
    ).toHaveAttribute("href", "https://actguard-console.basespan.workers.dev");
    await expect(
      page.getByTestId("suite-nav").getByRole("link", { name: "Chaos & Trace Bench" })
    ).toHaveAttribute("href", "https://actguard-infra-chaos-edge.basespan.workers.dev");
    await assertNoHorizontalOverflow(page);

    // Flow 1: Append double-entry & Verify Genesis-to-Head
    await page.getByTestId("btn-toggle-append").click();
    await page.getByTestId("btn-submit-entry").click();
    await expect(page.getByTestId("verify-proof-banner")).toBeVisible();

    await page.getByTestId("btn-verify-chain").click();
    await expect(page.getByTestId("verify-proof-banner")).toContainText(
      "Genesis-to-Head Proof Verified"
    );

    // Flow 2: 1-Click 1-Bit Tamper Simulator + Pinpoint + Restore
    await page.getByTestId("btn-simulate-tamper").click();
    await expect(page.getByTestId("tamper-alert-banner")).toBeVisible();
    await expect(page.getByTestId("tamper-snippet-diff")).toBeVisible();
    await expect(page.getByTestId("integrity-chip")).toContainText(
      "TAMPER AT SEQ #"
    );

    await page.getByTestId("btn-restore-clean").click();
    await expect(page.getByTestId("integrity-chip")).toContainText(
      "CHAIN INTACT"
    );
    await expect(page.getByTestId("tamper-alert-banner")).toBeHidden();

    // Flow 3: Point-in-Time Sequence Replay
    await page.getByTestId("tab-replay").click();
    await expect(page.getByTestId("panel-replay-workbench")).toBeVisible();
    await page.getByTestId("btn-run-replay").click();
    await expect(page.getByTestId("replay-results")).toBeVisible();
    await expect(page.getByTestId("replay-balances-table")).toBeVisible();
    await assertNoHorizontalOverflow(page);

    // Flow 4: Peppol BIS 3.0 / EU ViDA / JP-PINT Validator Sandbox
    await page.getByTestId("tab-validator").click();
    await expect(page.getByTestId("panel-invoice-validator")).toBeVisible();
    const fixtureButtons = page.locator('[data-testid^="fixture-btn-"]');
    await expect(fixtureButtons).toHaveCount(6);

    await page.getByTestId("btn-validate-invoice").click();
    await expect(page.getByTestId("validator-status-badge")).toBeVisible();
    await expect(
      page.getByTestId("validator-diagnostics-table")
    ).toBeVisible();

    await page.getByTestId("btn-commit-invoice").click();
    await expect(page.getByTestId("validator-status-badge")).toContainText(
      "COMPLIANT"
    );
    await assertNoHorizontalOverflow(page);

    // Flow 5: Live In-App W3C Trace Waterfall
    await page.getByTestId("tab-traces").click();
    await expect(page.getByTestId("panel-trace-waterfall")).toBeVisible();
    await page.getByTestId("btn-refresh-traces").click();
    await expect(page.getByTestId("trace-waterfall-table")).toBeVisible();
    await expect(page.getByTestId("span-attributes-drawer")).toBeVisible();
    await assertNoHorizontalOverflow(page);
  });

  test("mobile (390x844) layout keeps zero horizontal overflow across tabs", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/");

    await expect(page.getByTestId("readiness-chip")).toContainText("API READY");
    await expect(page.getByTestId("suite-nav")).toBeVisible();
    await expect(
      page.getByTestId("suite-nav").getByRole("link", { name: "ActGuard Console" })
    ).toHaveAttribute("href", "https://actguard-console.basespan.workers.dev");
    await expect(
      page.getByTestId("suite-nav").getByRole("link", { name: "Chaos & Trace Bench" })
    ).toHaveAttribute("href", "https://actguard-infra-chaos-edge.basespan.workers.dev");
    await assertNoHorizontalOverflow(page);

    await page.getByTestId("tab-replay").click();
    await page.getByTestId("btn-run-replay").click();
    await expect(page.getByTestId("replay-results")).toBeVisible();
    await assertNoHorizontalOverflow(page);

    await page.getByTestId("tab-validator").click();
    await page.getByTestId("btn-validate-invoice").click();
    await expect(page.getByTestId("validator-diagnostics-table")).toBeVisible();
    await assertNoHorizontalOverflow(page);

    await page.getByTestId("tab-traces").click();
    await expect(page.getByTestId("panel-trace-waterfall")).toBeVisible();
    await assertNoHorizontalOverflow(page);
  });
});
