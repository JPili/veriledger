import { DurableObject } from "cloudflare:workers";
import {
  MAX_USDC_TRANSFERS,
  SEEDED_BASE_SEPOLIA_TRANSFERS,
  fetchBaseSepoliaUsdcWindow,
  toPublicUsdcStreamPayload,
  type UsdcStreamPayload,
  type UsdcTransferRecord,
} from "./usdc-cron";

export const NEON_AWAKE_CAP_MS = 41_400_000; // 11.5h / UTC day
const NEON_HIT_MAX_GAP_MS = 300_000;
const BILLING_PAUSE_COOLDOWN_MS = 60_000;
const UNREACHABLE_COOLDOWN_MS = 60_000;
const WAKE_COOLDOWN_MS = 15_000;
const WAKE_ACTIVE_TTL_MS = 60_000;
const DEFAULT_WAKE_MAX_MS = 10_000;
const DEFAULT_WAKE_POLL_INTERVAL_MS = 2_000;
const READ_IP_LIMIT = 60;
const READ_IP_WINDOW_MS = 60_000;
const MAX_CACHE_ENTRIES = 64;

export interface GlobalGateEnv {
  ORIGIN_API_URL?: string;
  ORIGIN_API_PREFIX?: string;
  ORIGIN_SHARED_SECRET?: string;
  ORIGIN_SECRET?: string;
  DAILY_WRITE_QUOTA?: string;
  WAKE_MAX_MS?: string;
  WAKE_POLL_INTERVAL_MS?: string;
}

export interface QuotaCheckResult {
  allowed: boolean;
  count: number;
  limit: number;
  utc_date: string;
  retry_after_seconds: number;
}

export interface CachedSnapshotRow {
  cached_at_ms: number;
  payload_json: string;
  etag: string;
}

export interface FallbackStatusResult {
  billing_paused: boolean;
  last_status: number;
  cooldown_until_ms: number;
  reason: string;
  origin_unreachable: boolean;
  neon_awake_ms: number;
  neon_cap_ms: number;
  neon_capped: boolean;
}

export interface NeonAwakeCheckResult {
  allowed: boolean;
  awake_ms: number;
  cap_ms: number;
  utc_date: string;
}

function currentUtcDate(nowMs = Date.now()): string {
  return new Date(nowMs).toISOString().slice(0, 10);
}

function secondsUntilUtcMidnight(): number {
  const now = new Date();
  const nextMidnight = Date.UTC(
    now.getUTCFullYear(),
    now.getUTCMonth(),
    now.getUTCDate() + 1,
    0,
    0,
    0,
    0,
  );
  return Math.max(1, Math.ceil((nextMidnight - now.getTime()) / 1000));
}

function parsePositiveInt(raw: string | undefined, fallback: number): number {
  if (!raw) return fallback;
  const parsed = Number(raw);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

export class GlobalGateDO extends DurableObject<GlobalGateEnv> {
  private initialized = false;

  private ensureSchema(): void {
    if (this.initialized) return;
    const sql = this.ctx.storage.sql;
    sql.exec(`
      CREATE TABLE IF NOT EXISTS daily_quota (
        utc_date TEXT PRIMARY KEY,
        count INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS snapshot_cache (
        cache_key TEXT PRIMARY KEY,
        cached_at_ms INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        etag TEXT NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS neon_awake_window (
        utc_date TEXT PRIMARY KEY,
        last_hit_ms INTEGER NOT NULL,
        awake_ms INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS billing_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        paused INTEGER NOT NULL,
        last_status INTEGER NOT NULL,
        cooldown_until_ms INTEGER NOT NULL,
        reason TEXT NOT NULL,
        unreachable_until_ms INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS wake_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        last_wake_ms INTEGER NOT NULL,
        active INTEGER NOT NULL,
        last_status INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS read_rate_window (
        ip TEXT PRIMARY KEY,
        window_start_ms INTEGER NOT NULL,
        count INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS base_sepolia_usdc_transfers (
        tx_hash TEXT PRIMARY KEY,
        block_number INTEGER NOT NULL,
        block_hash TEXT NOT NULL,
        from_addr TEXT NOT NULL,
        to_addr TEXT NOT NULL,
        amount_usdc TEXT NOT NULL,
        basescan_url TEXT NOT NULL,
        status TEXT NOT NULL,
        seen_at_ms INTEGER NOT NULL
      )
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS base_sepolia_meta (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        window_from INTEGER NOT NULL,
        window_to INTEGER NOT NULL,
        rpc_used TEXT NOT NULL,
        reorg_detected INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL
      )
    `);
    this.initialized = true;
  }

  async checkAndConsume(limit = 300): Promise<QuotaCheckResult> {
    this.ensureSchema();
    const utcDate = currentUtcDate();
    const retryAfterSeconds = secondsUntilUtcMidnight();

    this.ctx.storage.sql.exec("DELETE FROM daily_quota WHERE utc_date < ?", utcDate);

    const rows = this.ctx.storage.sql
      .exec<{ count: number }>(
        "SELECT count FROM daily_quota WHERE utc_date = ?",
        utcDate,
      )
      .toArray();
    const currentCount = rows.length > 0 ? Number(rows[0].count) : 0;

    if (currentCount >= limit) {
      return {
        allowed: false,
        count: currentCount,
        limit,
        utc_date: utcDate,
        retry_after_seconds: retryAfterSeconds,
      };
    }

    const nextCount = currentCount + 1;
    this.ctx.storage.sql.exec(
      `INSERT INTO daily_quota (utc_date, count) VALUES (?, ?)
       ON CONFLICT(utc_date) DO UPDATE SET count = excluded.count`,
      utcDate,
      nextCount,
    );

    return {
      allowed: true,
      count: nextCount,
      limit,
      utc_date: utcDate,
      retry_after_seconds: retryAfterSeconds,
    };
  }

  async getCache(key: string): Promise<CachedSnapshotRow | null> {
    this.ensureSchema();
    const rows = this.ctx.storage.sql
      .exec<{ cached_at_ms: number; payload_json: string; etag: string }>(
        "SELECT cached_at_ms, payload_json, etag FROM snapshot_cache WHERE cache_key = ?",
        key,
      )
      .toArray();
    if (rows.length === 0) return null;
    const row = rows[0];
    return {
      cached_at_ms: Number(row.cached_at_ms),
      payload_json: String(row.payload_json),
      etag: String(row.etag),
    };
  }

  async putCache(
    key: string,
    cachedAtMs: number,
    payloadJson: string,
    etag: string,
  ): Promise<void> {
    this.ensureSchema();
    this.ctx.storage.sql.exec(
      `INSERT INTO snapshot_cache (cache_key, cached_at_ms, payload_json, etag)
       VALUES (?, ?, ?, ?)
       ON CONFLICT(cache_key) DO UPDATE SET
         cached_at_ms = excluded.cached_at_ms,
         payload_json = excluded.payload_json,
         etag = excluded.etag`,
      key,
      cachedAtMs,
      payloadJson,
      etag,
    );
    this.ctx.storage.sql.exec(
      `DELETE FROM snapshot_cache WHERE cache_key NOT IN (
        SELECT cache_key FROM snapshot_cache ORDER BY cached_at_ms DESC LIMIT ?
      )`,
      MAX_CACHE_ENTRIES,
    );
  }

  async purgeCache(key?: string): Promise<void> {
    this.ensureSchema();
    if (!key || key === "*") {
      this.ctx.storage.sql.exec("DELETE FROM snapshot_cache");
    } else {
      this.ctx.storage.sql.exec(
        "DELETE FROM snapshot_cache WHERE cache_key = ?",
        key,
      );
    }
  }

  async checkNeonAwakeAndRecord(): Promise<NeonAwakeCheckResult> {
    this.ensureSchema();
    const now = Date.now();
    const utcDate = currentUtcDate(now);
    this.ctx.storage.sql.exec(
      "DELETE FROM neon_awake_window WHERE utc_date < ?",
      utcDate,
    );

    const rows = this.ctx.storage.sql
      .exec<{ last_hit_ms: number; awake_ms: number }>(
        "SELECT last_hit_ms, awake_ms FROM neon_awake_window WHERE utc_date = ?",
        utcDate,
      )
      .toArray();
    const currentAwake = rows.length > 0 ? Number(rows[0].awake_ms) : 0;
    const lastHitMs = rows.length > 0 ? Number(rows[0].last_hit_ms) : 0;

    if (currentAwake >= NEON_AWAKE_CAP_MS) {
      return {
        allowed: false,
        awake_ms: currentAwake,
        cap_ms: NEON_AWAKE_CAP_MS,
        utc_date: utcDate,
      };
    }

    const delta =
      lastHitMs > 0
        ? Math.min(NEON_HIT_MAX_GAP_MS, Math.max(0, now - lastHitMs))
        : 0;
    const nextAwake = currentAwake + delta;

    if (nextAwake >= NEON_AWAKE_CAP_MS) {
      this.ctx.storage.sql.exec(
        `INSERT INTO neon_awake_window (utc_date, last_hit_ms, awake_ms)
         VALUES (?, ?, ?)
         ON CONFLICT(utc_date) DO UPDATE SET awake_ms = excluded.awake_ms`,
        utcDate,
        lastHitMs > 0 ? lastHitMs : now,
        nextAwake,
      );
      return {
        allowed: false,
        awake_ms: nextAwake,
        cap_ms: NEON_AWAKE_CAP_MS,
        utc_date: utcDate,
      };
    }

    this.ctx.storage.sql.exec(
      `INSERT INTO neon_awake_window (utc_date, last_hit_ms, awake_ms)
       VALUES (?, ?, ?)
       ON CONFLICT(utc_date) DO UPDATE SET
         last_hit_ms = excluded.last_hit_ms,
         awake_ms = excluded.awake_ms`,
      utcDate,
      now,
      nextAwake,
    );

    return {
      allowed: true,
      awake_ms: nextAwake,
      cap_ms: NEON_AWAKE_CAP_MS,
      utc_date: utcDate,
    };
  }

  async getFallbackStatus(): Promise<FallbackStatusResult> {
    this.ensureSchema();
    const now = Date.now();
    const utcDate = currentUtcDate(now);
    const bRows = this.ctx.storage.sql
      .exec<{
        paused: number;
        last_status: number;
        cooldown_until_ms: number;
        reason: string;
        unreachable_until_ms: number;
      }>(
        "SELECT paused, last_status, cooldown_until_ms, reason, unreachable_until_ms FROM billing_state WHERE id = 1",
      )
      .toArray();
    const b = bRows[0];
    const billingPaused = Boolean(b && b.paused === 1 && Number(b.cooldown_until_ms) > now);
    const originUnreachable = Boolean(b && Number(b.unreachable_until_ms) > now);

    const nRows = this.ctx.storage.sql
      .exec<{ awake_ms: number }>(
        "SELECT awake_ms FROM neon_awake_window WHERE utc_date = ?",
        utcDate,
      )
      .toArray();
    const neonAwakeMs = nRows.length > 0 ? Number(nRows[0].awake_ms) : 0;

    return {
      billing_paused: billingPaused,
      last_status: b ? Number(b.last_status) : 200,
      cooldown_until_ms: b ? Number(b.cooldown_until_ms) : 0,
      reason: b ? String(b.reason) : "",
      origin_unreachable: originUnreachable,
      neon_awake_ms: neonAwakeMs,
      neon_cap_ms: NEON_AWAKE_CAP_MS,
      neon_capped: neonAwakeMs >= NEON_AWAKE_CAP_MS,
    };
  }

  async setBillingPaused(
    status: number,
    reason = "billing-paused-403",
  ): Promise<void> {
    this.ensureSchema();
    const now = Date.now();
    const cooldownUntil = now + BILLING_PAUSE_COOLDOWN_MS;
    this.ctx.storage.sql.exec(
      `INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms)
       VALUES (1, 1, ?, ?, ?, 0)
       ON CONFLICT(id) DO UPDATE SET
         paused = 1,
         last_status = excluded.last_status,
         cooldown_until_ms = excluded.cooldown_until_ms,
         reason = excluded.reason`,
      status,
      cooldownUntil,
      reason,
    );
  }

  private clearBillingAndUnreachable(): void {
    this.ctx.storage.sql.exec(
      `INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms)
       VALUES (1, 0, 200, 0, '', 0)
       ON CONFLICT(id) DO UPDATE SET
         paused = 0,
         last_status = 200,
         cooldown_until_ms = 0,
         reason = '',
         unreachable_until_ms = 0`,
    );
  }

  private setOriginUnreachable(status: number, now = Date.now()): void {
    this.ctx.storage.sql.exec(
      `INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms)
       VALUES (1, 0, ?, 0, 'origin-unreachable', ?)
       ON CONFLICT(id) DO UPDATE SET
         last_status = excluded.last_status,
         unreachable_until_ms = excluded.unreachable_until_ms`,
      status,
      now + UNREACHABLE_COOLDOWN_MS,
    );
  }

  async triggerWake(
    originBase: string,
    originPrefix: string,
    originSecret: string | null,
  ): Promise<{ started: boolean }> {
    this.ensureSchema();
    const now = Date.now();
    const rows = this.ctx.storage.sql
      .exec<{ last_wake_ms: number; active: number; last_status: number }>(
        "SELECT last_wake_ms, active, last_status FROM wake_state WHERE id = 1",
      )
      .toArray();
    const current = rows[0];
    const hasActiveProbe =
      current !== undefined &&
      current.active === 1 &&
      now - Number(current.last_wake_ms) < WAKE_ACTIVE_TTL_MS;
    const withinCooldown =
      current !== undefined &&
      Number(current.last_wake_ms) > 0 &&
      now - Number(current.last_wake_ms) < WAKE_COOLDOWN_MS;

    if (hasActiveProbe || withinCooldown) {
      return { started: false };
    }

    this.ctx.storage.sql.exec(
      `INSERT INTO wake_state (id, last_wake_ms, active, last_status)
       VALUES (1, ?, 1, 202)
       ON CONFLICT(id) DO UPDATE SET last_wake_ms = excluded.last_wake_ms, active = 1, last_status = 202`,
      now,
    );

    this.ctx.waitUntil(
      this.probeOriginUntilAwake(originBase, originPrefix, originSecret, now),
    );
    return { started: true };
  }

  async probeOriginUntilAwake(
    originBase: string,
    originPrefix: string,
    originSecret: string | null,
    startedAtMs = Date.now(),
  ): Promise<{ status: number; billing_paused: boolean }> {
    this.ensureSchema();
    const maxMs = parsePositiveInt(this.env.WAKE_MAX_MS, DEFAULT_WAKE_MAX_MS);
    const pollMs = parsePositiveInt(
      this.env.WAKE_POLL_INTERVAL_MS,
      DEFAULT_WAKE_POLL_INTERVAL_MS,
    );

    const normalizedPrefix = originPrefix.replace(/\/+$/, "");
    const target = `${originBase}${normalizedPrefix ? `${normalizedPrefix}/healthz` : "/readyz"}`;
    const headers: Record<string, string> = {};
    if (originSecret) {
      headers["X-Origin-Secret"] = originSecret;
    }

    while (true) {
      let status = 503;
      try {
        const resp = await fetch(target, {
          method: "GET",
          headers,
          signal: AbortSignal.timeout(2_500),
        });
        status = resp.status;
        await resp.body?.cancel().catch(() => {});

        // Fail-fast on 402/403/404: health probe is unauthenticated and never returns app RBAC errors.
        if (status === 402 || status === 403 || status === 404) {
          await this.setBillingPaused(status, "billing-paused-403");
          this.ctx.storage.sql.exec(
            "UPDATE wake_state SET active = 0, last_status = ? WHERE id = 1",
            status,
          );
          return { status, billing_paused: true };
        }

        if (resp.ok) {
          this.clearBillingAndUnreachable();
          this.ctx.storage.sql.exec(
            "UPDATE wake_state SET active = 0, last_status = ? WHERE id = 1",
            status,
          );
          return { status, billing_paused: false };
        }
      } catch {
        status = 503;
      }

      const elapsed = Date.now() - startedAtMs;
      if (elapsed >= maxMs) {
        this.setOriginUnreachable(status, Date.now());
        this.ctx.storage.sql.exec(
          "UPDATE wake_state SET active = 0, last_status = ? WHERE id = 1",
          status,
        );
        return { status, billing_paused: false };
      }

      await new Promise((resolve) =>
        setTimeout(resolve, Math.min(pollMs, maxMs - elapsed)),
      );
    }
  }

  async checkReadRateLimit(ip: string): Promise<{ success: boolean }> {
    this.ensureSchema();
    const key = ip.trim() || "anonymous";
    const now = Date.now();
    this.ctx.storage.sql.exec(
      "DELETE FROM read_rate_window WHERE window_start_ms < ?",
      now - READ_IP_WINDOW_MS,
    );

    const rows = this.ctx.storage.sql
      .exec<{ window_start_ms: number; count: number }>(
        "SELECT window_start_ms, count FROM read_rate_window WHERE ip = ?",
        key,
      )
      .toArray();
    const current = rows[0];

    if (!current || now - Number(current.window_start_ms) >= READ_IP_WINDOW_MS) {
      this.ctx.storage.sql.exec(
        `INSERT INTO read_rate_window (ip, window_start_ms, count) VALUES (?, ?, 1)
         ON CONFLICT(ip) DO UPDATE SET window_start_ms = excluded.window_start_ms, count = 1`,
        key,
        now,
      );
      return { success: true };
    }

    if (Number(current.count) >= READ_IP_LIMIT) {
      return { success: false };
    }

    this.ctx.storage.sql.exec(
      "UPDATE read_rate_window SET count = ? WHERE ip = ?",
      Number(current.count) + 1,
      key,
    );
    return { success: true };
  }

  private readStoredUsdcStream(): UsdcStreamPayload {
    const rows = this.ctx.storage.sql
      .exec<{
        tx_hash: string;
        block_number: number;
        block_hash: string;
        from_addr: string;
        to_addr: string;
        amount_usdc: string;
        basescan_url: string;
        status: string;
      }>(
        `SELECT tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status
         FROM base_sepolia_usdc_transfers
         ORDER BY block_number DESC, seen_at_ms DESC
         LIMIT ?`,
        MAX_USDC_TRANSFERS,
      )
      .toArray();

    const metaRows = this.ctx.storage.sql
      .exec<{
        window_from: number;
        window_to: number;
        rpc_used: string;
        reorg_detected: number;
      }>(
        "SELECT window_from, window_to, rpc_used, reorg_detected FROM base_sepolia_meta WHERE id = 1",
      )
      .toArray();
    const meta = metaRows[0];

    if (rows.length === 0) {
      const seeded = SEEDED_BASE_SEPOLIA_TRANSFERS;
      return toPublicUsdcStreamPayload(
        seeded,
        { from: 75629120, to: 75629270 },
        "seeded-historical-fallback",
        false,
      );
    }

    const records: UsdcTransferRecord[] = rows.map((r) => ({
      tx_hash: String(r.tx_hash),
      block_number: Number(r.block_number),
      block_hash: String(r.block_hash),
      from: String(r.from_addr),
      to: String(r.to_addr),
      amount_usdc: String(r.amount_usdc),
      basescan_url: String(r.basescan_url),
      status: r.status === "REORG_DETECTED" ? "REORG_DETECTED" : "FINALIZED",
    }));

    return toPublicUsdcStreamPayload(
      records,
      {
        from: meta ? Number(meta.window_from) : 75629120,
        to: meta ? Number(meta.window_to) : 75629270,
      },
      meta ? String(meta.rpc_used) : "seeded-historical-fallback",
      Boolean(
        (meta && Number(meta.reorg_detected) === 1) ||
          records.some((r) => r.status === "REORG_DETECTED"),
      ),
    );
  }

  async syncUsdcTransfers(fetchImpl: typeof fetch = globalThis.fetch): Promise<UsdcStreamPayload> {
    this.ensureSchema();
    const fetched = await fetchBaseSepoliaUsdcWindow(fetchImpl);
    if (!fetched) {
      return this.readStoredUsdcStream();
    }

    const now = Date.now();
    // Detect overlapping block hash mismatches -> append REORG_DETECTED compensation record
    const existingOverlap = this.ctx.storage.sql
      .exec<{
        tx_hash: string;
        block_number: number;
        block_hash: string;
        from_addr: string;
        to_addr: string;
        amount_usdc: string;
        basescan_url: string;
        status: string;
      }>(
        `SELECT tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status
         FROM base_sepolia_usdc_transfers
         WHERE block_number >= ? AND block_number <= ?`,
        fetched.fromBlock,
        fetched.toBlock,
      )
      .toArray();

    const newBlockHashes = new Map<number, string>();
    for (const t of fetched.transfers) {
      if (t.block_hash) {
        newBlockHashes.set(t.block_number, t.block_hash);
      }
    }

    let reorgDetected = false;
    for (const prev of existingOverlap) {
      const prevBlock = Number(prev.block_number);
      const prevBlockHash = String(prev.block_hash).toLowerCase();
      const newBlockHash = newBlockHashes.get(prevBlock);
      if (prevBlockHash && newBlockHash && prevBlockHash !== newBlockHash) {
        reorgDetected = true;
        const compKey = `${prev.tx_hash}-reorg-${now}`;
        this.ctx.storage.sql.exec(
          `INSERT OR REPLACE INTO base_sepolia_usdc_transfers
           (tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status, seen_at_ms)
           VALUES (?, ?, ?, ?, ?, ?, ?, 'REORG_DETECTED', ?)`,
          compKey,
          prevBlock,
          newBlockHash,
          String(prev.from_addr),
          String(prev.to_addr),
          String(prev.amount_usdc),
          String(prev.basescan_url),
          now,
        );
      }
    }

    for (const t of fetched.transfers) {
      this.ctx.storage.sql.exec(
        `INSERT OR REPLACE INTO base_sepolia_usdc_transfers
         (tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status, seen_at_ms)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        t.tx_hash,
        t.block_number,
        t.block_hash,
        t.from,
        t.to,
        t.amount_usdc,
        t.basescan_url,
        t.status,
        now,
      );
    }

    // Keep <= 50 transfers
    this.ctx.storage.sql.exec(
      `DELETE FROM base_sepolia_usdc_transfers WHERE tx_hash NOT IN (
        SELECT tx_hash FROM base_sepolia_usdc_transfers
        ORDER BY block_number DESC, seen_at_ms DESC
        LIMIT ?
      )`,
      MAX_USDC_TRANSFERS,
    );

    this.ctx.storage.sql.exec(
      `INSERT INTO base_sepolia_meta (id, window_from, window_to, rpc_used, reorg_detected, updated_at_ms)
       VALUES (1, ?, ?, ?, ?, ?)
       ON CONFLICT(id) DO UPDATE SET
         window_from = excluded.window_from,
         window_to = excluded.window_to,
         rpc_used = excluded.rpc_used,
         reorg_detected = excluded.reorg_detected,
         updated_at_ms = excluded.updated_at_ms`,
      fetched.fromBlock,
      fetched.toBlock,
      fetched.rpcUsed,
      reorgDetected ? 1 : 0,
      now,
    );

    return this.readStoredUsdcStream();
  }

  async getUsdcStream(): Promise<UsdcStreamPayload> {
    this.ensureSchema();
    return this.readStoredUsdcStream();
  }
}
