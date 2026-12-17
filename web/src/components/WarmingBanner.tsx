"use client";

import React from "react";
import { AlertTriangle, Clock, RefreshCw } from "lucide-react";

interface WarmingBannerProps {
  phase: string;
  countdownMs: number;
  initialMs: number;
  retryAttempt: number;
  endpoint?: string;
  onRetryNow: () => void;
}

export function WarmingBanner({
  phase,
  countdownMs,
  initialMs,
  retryAttempt,
  endpoint,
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
        <span className="warmup-message">
          <span className="badge badge--quarantine">
            <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" />
            <span>202 WARMING UP</span>
          </span>
          <Clock size={15} strokeWidth={2} aria-hidden="true" />
          <span>
            <strong>Origin warming up ({phase})</strong> ·{" "}
            {endpoint ? (
              <>
                Waking compute backend for{" "}
                <span className="mono">{endpoint}</span>.
              </>
            ) : (
              "Hydrating PostgreSQL ledger & Kafka tail."
            )}{" "}
            Retry #{retryAttempt + 1} in{" "}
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
