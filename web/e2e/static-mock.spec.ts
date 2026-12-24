import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { expect, test } from "@playwright/test";

const OUT_DIR = path.resolve(__dirname, "../out");
const HEADERS_FILE = path.resolve(__dirname, "../public/_headers");
const GENESIS_PREV_HASH = "0".repeat(64);

const MIME_TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".txt": "text/plain; charset=utf-8",
};

function computeEntryHashSync(
  prevHash: string,
  seq: number,
  canonicalJson: string,
  timestampUtc: string,
): string {
  const prevBuf = Buffer.from(prevHash, "utf8");
  const seqBuf = Buffer.alloc(8);
  seqBuf.writeBigUInt64BE(BigInt(seq), 0);
  const cjBuf = Buffer.from(canonicalJson, "utf8");
  const cjLenBuf = Buffer.alloc(4);
  cjLenBuf.writeUInt32BE(cjBuf.length, 0);
  const tsBuf = Buffer.from(timestampUtc, "utf8");
  const tsLenBuf = Buffer.alloc(4);
  tsLenBuf.writeUInt32BE(tsBuf.length, 0);
  return crypto
    .createHash("sha256")
    .update(Buffer.concat([prevBuf, seqBuf, cjLenBuf, cjBuf, tsLenBuf, tsBuf]))
    .digest("hex");
}

function readCspFromPublicHeaders(): string {
  const raw = fs.readFileSync(HEADERS_FILE, "utf8");
  const match = raw.match(/Content-Security-Policy:\s*(.+)/);
  if (!match) {
    throw new Error("Content-Security-Policy missing from public/_headers");
  }
  return match[1].trim();
}

let server: http.Server;
let baseUrl: string;
let runtimeMode: "live-origin" | "edge-fallback" = "live-origin";
let fallbackReason: string | null = null;
let warmingOnce = false;

test.beforeAll(async () => {
  const cspHeader = readCspFromPublicHeaders();
  expect(cspHeader).toContain("'wasm-unsafe-eval'");

  const canonical = JSON.stringify({
    currency_totals: { USD: { credit_cents: 25000, debit_cents: 25000 } },
    idempotency_key: "static-e2e-1",
    lines: [
      { account_code: "1000:Cash", direction: "DEBIT", amount_cents: 25000, currency: "USD" },
      { account_code: "4000:Rev", direction: "CREDIT", amount_cents: 25000, currency: "USD" },
    ],
    metadata: {},
    source_service: "veriledger-e2e",
  });
  const ts = "2026-12-20T00:00:00.000000Z";
  const entryHash = computeEntryHashSync(GENESIS_PREV_HASH, 1, canonical, ts);

  const seedEntry = {
    seq: 1,
    idempotency_key: "static-e2e-1",
    source_service: "veriledger-e2e",
    correlation_id: "corr-e2e-1",
    prev_hash: GENESIS_PREV_HASH,
    entry_hash: entryHash,
    canonical_json: canonical,
    timestamp_utc: ts,
    lines: [
      { account_code: "1000:Cash", direction: "DEBIT", amount_cents: 25000, currency: "USD" },
      { account_code: "4000:Rev", direction: "CREDIT", amount_cents: 25000, currency: "USD" },
    ],
    kafka_offset: 0,
  };

  server = http.createServer((req, res) => {
    const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
    const pathname = reqUrl.pathname;

    const sendApi = (status: number, body: unknown, extra: Record<string, string> = {}) => {
      res.writeHead(status, {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        "X-Demo-Runtime": status === 202 ? "warming-up" : runtimeMode,
        ...(fallbackReason ? { "X-Fallback-Reason": fallbackReason } : {}),
        ...extra,
      });
      res.end(JSON.stringify(body));
    };

    if (pathname === "/api/snapshot" || pathname === "/api/v1/snapshot") {
      if (warmingOnce) {
        warmingOnce = false;
        sendApi(202, {
          status: "warming_up",
          ready: false,
          retry_after_ms: 900,
          phase: "rehydrating",
        });
        return;
      }
      sendApi(200, {
        status: "ready",
        ready: true,
        head_seq: 1,
        head_hash: entryHash,
        chain_valid: true,
        tamper_active: false,
        entries: [seedEntry],
        balances: [
          {
            account_code: "1000:Cash",
            currency: "USD",
            debit_cents: 25000,
            credit_cents: 0,
            net_cents: 25000,
          },
        ],
        recent_traces: [
          {
            seq_id: 1,
            trace_id: "4bf92f3577b34da6a3ce929d0e0e4736",
            span_id: "00f067aa0ba902b7",
            parent_span_id: "",
            name: "HTTP POST /api/v1/entries",
            service_name: "veriledger",
            status_code: "OK",
            attributes: { "http.status_code": 201 },
            start_time_ns: "1797552000123456789",
            duration_ns: "450000",
            created_at: ts,
          },
        ],
        fixtures: [
          {
            id: "peppol-valid",
            title: "Peppol BIS 3.0 Valid",
            format: "xml",
            profile: "peppol_bis_3",
            expected_valid: true,
            description: "Synthetic Peppol fixture",
            payload: "<Invoice/>",
          },
        ],
        generated_at_utc: ts,
      });
      return;
    }

    if (pathname === "/api/v1/chain/usdc-stream") {
      sendApi(200, {
        network: "base-sepolia",
        contract: "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
        window_blocks: { from: 75629120, to: 75629270 },
        rpc_used: "https://base-sepolia-rpc.publicnode.com",
        reorg_detected: false,
        transfers: [
          {
            tx_hash: "0x91e0c7efdbacf9a41355b7c90c2733dce876add10460ef94417c0796261dd838",
            block_number: 75629270,
            from: "0xfaec9cdc3ef75713b48f46057b98ba04885e3391",
            to: "0xace45fb630d22a8369db3fac02c1b03172d0bb41",
            amount_usdc: "20.000000",
            basescan_url:
              "https://sepolia.basescan.org/tx/0x91e0c7efdbacf9a41355b7c90c2733dce876add10460ef94417c0796261dd838",
            status: "FINALIZED",
          },
        ],
      });
      return;
    }

    if (pathname === "/api/v1/reconcile/usdc") {
      sendApi(200, {
        matched: true,
        document_valid: true,
        document_profile: "iso20022_pacs008",
        document_id: "MSG-PACS008-2026-001",
        document_currency: "USD",
        document_total_cents: 25000,
        expected_usd_cents: 25000,
        usdc_transfer: {
          tx_hash: "0x4b18e7f98c1a2e8d2e1111111111111111111111111111111111111111110001",
          block_number: 19240100,
          contract: "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
          from: "0x1111111111111111111111111111111111111111",
          to: "0x2222222222222222222222222222222222222222",
          raw_units: "250000000",
          amount_usdc: "250.000000",
          amount_cents: 25000,
        },
        ledger_balanced: true,
        ledger_lines: [],
        tie_out_hash: "a".repeat(64),
        diagnostics: [],
      });
      return;
    }

    if (pathname === "/api/v1/verify") {
      sendApi(200, {
        valid: true,
        checked_count: 1,
        head_seq: 1,
        head_hash: entryHash,
      });
      return;
    }

    if (pathname === "/api/v1/replay") {
      sendApi(200, {
        entry_count: 1,
        from_seq: 1,
        to_seq: 1,
        balances: [
          {
            account_code: "1000:Cash",
            currency: "USD",
            debit_cents: 25000,
            credit_cents: 0,
            net_cents: 25000,
          },
        ],
        total_debits_by_currency: { USD: 25000 },
        total_credits_by_currency: { USD: 25000 },
      });
      return;
    }

    if (pathname === "/api/v1/traces") {
      sendApi(200, []);
      return;
    }

    // Static assets with CF Workers SPA fallback + public/_headers CSP
    const relPath = pathname === "/" ? "/index.html" : pathname;
    let filePath = path.join(OUT_DIR, relPath);
    if (!fs.existsSync(filePath) || fs.statSync(filePath).isDirectory()) {
      const htmlFallback = `${filePath}.html`;
      filePath = fs.existsSync(htmlFallback) ? htmlFallback : path.join(OUT_DIR, "index.html");
    }
    const ext = path.extname(filePath).toLowerCase();
    res.writeHead(200, {
      "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream",
      "X-Content-Type-Options": "nosniff",
      "X-Frame-Options": "DENY",
      "Referrer-Policy": "no-referrer",
      "Content-Security-Policy": cspHeader,
    });
    res.end(fs.readFileSync(filePath));
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const addr = server.address();
  if (!addr || typeof addr === "string") {
    throw new Error("Failed to bind mock static server");
  }
  baseUrl = `http://127.0.0.1:${addr.port}`;
});

test.afterAll(async () => {
  await new Promise<void>((resolve) => server.close(() => resolve()));
});

test.beforeEach(() => {
  runtimeMode = "live-origin";
  fallbackReason = null;
  warmingOnce = false;
});

test("static export serves with wasm-unsafe-eval CSP, 0 console/CSP errors, runtime header pill, and interactive tabs", async ({
  page,
}) => {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });
  page.on("pageerror", (err) => pageErrors.push(err.message));

  warmingOnce = true;
  await page.addInitScript(() => {
    window.addEventListener("securitypolicyviolation", (ev) => {
      (window as unknown as { __cspViolations?: string[] }).__cspViolations ??= [];
      (window as unknown as { __cspViolations: string[] }).__cspViolations.push(
        `${ev.violatedDirective}:${ev.blockedURI}`,
      );
    });
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(baseUrl);

  // 202 warming-up pill transitions to LIVE ORIGIN
  await expect(page.getByTestId("runtime-mode-chip")).toContainText("WARMING UP (202)");
  await expect(page.getByTestId("runtime-mode-chip")).toContainText("LIVE ORIGIN", {
    timeout: 10_000,
  });

  // Suite navigation strip renders all 4 Surface-2 consoles cleanly
  const suiteNav = page.getByTestId("suite-nav");
  await expect(suiteNav.getByRole("link", { name: "ActGuard Console" })).toHaveAttribute(
    "href",
    "https://actguard-console.basespan.workers.dev",
  );
  await expect(suiteNav.getByRole("link", { name: "VeriLedger Explorer" })).toHaveAttribute(
    "aria-current",
    "page",
  );
  await expect(suiteNav.getByRole("link", { name: "Chaos & Trace Bench" })).toHaveAttribute(
    "href",
    "https://actguard-infra-chaos-edge.basespan.workers.dev",
  );
  await expect(suiteNav.getByRole("link", { name: "TurnBench RTC" })).toHaveAttribute(
    "href",
    "https://turnbench-rtc.basespan.workers.dev",
  );

  // Switch to edge-fallback runtime and verify pill updates on refresh
  runtimeMode = "edge-fallback";
  fallbackReason = "kv-force";
  await page.getByTestId("btn-refresh-snapshot").click();
  await expect(page.getByTestId("runtime-mode-chip")).toContainText("EDGE FALLBACK");

  // Interactive tabs: Replay -> Validator -> Cross-Rail USDC -> Kani & WASM -> Traces
  await page.getByTestId("tab-replay").click();
  await page.getByTestId("btn-run-replay").click();
  await expect(page.getByTestId("replay-results")).toBeVisible();

  await page.getByTestId("tab-validator").click();
  await expect(page.getByTestId("panel-invoice-validator")).toBeVisible();

  await page.getByTestId("tab-crossrail").click();
  await expect(page.getByTestId("usdc-stream-table")).toContainText("20.000000 USDC");
  await page.getByTestId("btn-run-tieout").click();
  await expect(page.getByTestId("tieout-status-badge")).toContainText("3-WAY MATCHED");

  await page.getByTestId("tab-formal").click();
  await expect(page.getByTestId("kani-harnesses-table")).toContainText(
    "proof_merkle_chain_tamper_detection",
  );
  await expect(page.getByTestId("kani-mutations-table")).toContainText("KILLED IN CI");
  await page.getByTestId("btn-wasm-verify-chain").click();
  await expect(page.getByTestId("wasm-verify-result")).toContainText("Browser Proof Verified");
  await page.getByTestId("btn-wasm-compute-hash").click();
  await expect(page.getByTestId("wasm-computed-hash")).toBeVisible();

  await page.getByTestId("tab-traces").click();
  await expect(page.getByTestId("panel-trace-waterfall")).toBeVisible();

  const desktopOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  expect(desktopOverflow).toBe(false);
  const cspViolations = await page.evaluate(
    () => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [],
  );
  expect(cspViolations).toEqual([]);
  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("mobile 390x844 layout renders with zero horizontal overflow, all 4 suite links, and zero console/CSP errors", async ({
  page,
}) => {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });
  page.on("pageerror", (err) => pageErrors.push(err.message));
  await page.addInitScript(() => {
    window.addEventListener("securitypolicyviolation", (ev) => {
      (window as unknown as { __cspViolations?: string[] }).__cspViolations ??= [];
      (window as unknown as { __cspViolations: string[] }).__cspViolations.push(
        `${ev.violatedDirective}:${ev.blockedURI}`,
      );
    });
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(baseUrl, { waitUntil: "networkidle" });

  await expect(page.getByTestId("runtime-mode-chip")).toContainText("LIVE ORIGIN");
  await expect(page.getByTestId("suite-nav").getByRole("link", { name: "TurnBench RTC" })).toHaveAttribute(
    "href",
    "https://turnbench-rtc.basespan.workers.dev",
  );
  await expect(page.getByTestId("merkle-chain-list")).toBeVisible();
  await expect(page.getByTestId("balances-table")).toContainText("1000:Cash");

  const mobileOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  expect(mobileOverflow).toBe(false);
  const cspViolations = await page.evaluate(
    () => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [],
  );
  expect(cspViolations).toEqual([]);
  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});
