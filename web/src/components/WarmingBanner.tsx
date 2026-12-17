"use client";

import React from "react";
import { Clock, RefreshCw } from "lucide-react";

interface WarmingBannerProps {
  phase: string;
  countdownMs: number;
  initialMs: number;
  retryAttempt: number;
  onRetryNow: () => void;
}

export function WarmingBanner({
  phase,
  countdownMs,
  initialMs,
  retryAttempt,
  onRetryNow,
}: WarmingBannerProps) {
  const secondsRemaining = Math.max(0.1, countdownMs / 1000).toFixed(1);
  const progressPct =
    initialMs > 0
      ? Math.min(100, Math.max(8, ((initialMs - countdownMs) / initialMs) * 100))
      : 40;

  return (
    <div
      className="warmup-strip"
      role="status"
      aria-live="polite"
      data-testid="warming-banner"
    >
      <div className="warmup-row">
        <span style={{ display: "inline-flex", alignItems: "center", gap: "8px" }}>
          <Clock size={16} strokeWidth={2} aria-hidden="true" />
          <span>
            <strong>202 Accepted: Warming Up ({phase})</strong> · Hydrating
            PostgreSQL ledger &amp; Kafka tail. Retry #{retryAttempt + 1} in{" "}
            <span className="mono">{secondsRemaining}s</span>.
          </span>
        </span>
        <button
          type="button"
          className="btn btn-compact"
          onClick={onRetryNow}
          data-testid="btn-warming-retry"
        >
          <RefreshCw size={13} strokeWidth={1.75} aria-hidden="true" />
          <span>Retry Now</span>
        </button>
      </div>
      <div className="warmup-track" aria-hidden="true">
        <div className="warmup-fill" style={{ width: `${progressPct}%` }} />
      </div>
    </div>
  );
}
