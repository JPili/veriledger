"use client";

import React from "react";
import {
  ExternalLink,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import { truncateHash } from "@/lib/format";
import type { DemoRuntimeMode } from "@/lib/types";

interface OperationalHeaderProps {
  readiness: "loading" | "warming_up" | "ready" | "error";
  demoRuntime?: DemoRuntimeMode;
  fallbackReason?: string | null;
  headSeq: number;
  headHash: string;
  chainValid: boolean;
  tamperActive: boolean;
  corruptedSeq?: number | null;
  busyAction: string | null;
  onVerifyChain: () => void;
  onSimulateTamper: () => void;
  onRestoreClean: () => void;
  onRefresh: () => void;
}

export function OperationalHeader({
  readiness,
  demoRuntime = "live-origin",
  fallbackReason = null,
  headSeq,
  headHash,
  chainValid,
  tamperActive,
  corruptedSeq,
  busyAction,
  onVerifyChain,
  onSimulateTamper,
  onRestoreClean,
  onRefresh,
}: OperationalHeaderProps) {
  const readinessDot =
    readiness === "ready"
      ? "status-dot status-dot--ok"
      : readiness === "warming_up"
        ? "status-dot status-dot--warn"
        : readiness === "error"
          ? "status-dot status-dot--err"
          : "status-dot status-dot--warn";

  const effectiveRuntime: DemoRuntimeMode =
    readiness === "warming_up"
      ? "warming-up"
      : readiness === "error" && demoRuntime === "live-origin"
        ? "offline-simulator"
        : demoRuntime;

  const runtimeLabel =
    effectiveRuntime === "live-origin"
      ? "LIVE ORIGIN"
      : effectiveRuntime === "edge-fallback"
        ? "EDGE FALLBACK"
        : effectiveRuntime === "warming-up"
          ? "WARMING UP (202)"
          : "OFFLINE SIMULATOR";

  const runtimeDot =
    effectiveRuntime === "live-origin"
      ? "status-dot status-dot--ok"
      : effectiveRuntime === "edge-fallback" || effectiveRuntime === "warming-up"
        ? "status-dot status-dot--warn"
        : "status-dot status-dot--err";

  const integrityBroken = tamperActive || !chainValid;
  const integrityDot = integrityBroken
    ? "status-dot status-dot--err"
    : "status-dot status-dot--ok";

  return (
    <header className="obsidian-bar">
      <nav
        className="suite-strip"
        aria-label="Distributed suite consoles"
        data-testid="suite-nav"
      >
        <div className="suite-strip-inner">
          <span className="suite-strip-label">Suite Consoles</span>
          <div className="suite-strip-links">
            <a
              className="suite-link"
              href="https://actguard-console.basespan.workers.dev"
              target="_blank"
              rel="noopener noreferrer"
            >
              <span>ActGuard Console</span>
              <ExternalLink size={11} strokeWidth={2} aria-hidden="true" />
            </a>
            <a
              className="suite-link suite-link--active"
              href="https://veriledger-edge.basespan.workers.dev"
              aria-current="page"
            >
              <span>VeriLedger Explorer</span>
            </a>
            <a
              className="suite-link"
              href="https://actguard-infra-chaos-edge.basespan.workers.dev"
              target="_blank"
              rel="noopener noreferrer"
            >
              <span>Chaos &amp; Trace Bench</span>
              <ExternalLink size={11} strokeWidth={2} aria-hidden="true" />
            </a>
            <a
              className="suite-link"
              href="https://turnbench-rtc.basespan.workers.dev"
              target="_blank"
              rel="noopener noreferrer"
            >
              <span>TurnBench RTC</span>
              <ExternalLink size={11} strokeWidth={2} aria-hidden="true" />
            </a>
          </div>
        </div>
      </nav>

      <div className="obsidian-inner">
        <div className="brand-cluster">
          <div className="brand-mark" aria-hidden="true">
            <ShieldCheck size={17} strokeWidth={2} />
          </div>
          <div>
            <h1 className="brand-title">VeriLedger</h1>
            <div className="brand-subtitle">
              Merkle Audit Ledger · Apache-2.0 · gRPC :50051
            </div>
          </div>
        </div>

        <div className="control-cluster">
          <div
            className="snapshot-chip"
            data-testid="runtime-mode-chip"
            title={
              fallbackReason
                ? `X-Demo-Runtime: ${effectiveRuntime} (${fallbackReason})`
                : `X-Demo-Runtime: ${effectiveRuntime}`
            }
          >
            <span className={runtimeDot} aria-hidden="true" />
            <span>{runtimeLabel}</span>
          </div>

          <div
            className="snapshot-chip"
            data-testid="readiness-chip"
            title="Read-only /api/snapshot readiness state"
          >
            <span className={readinessDot} aria-hidden="true" />
            <span>
              {readiness === "ready"
                ? "API READY"
                : readiness === "warming_up"
                  ? "202 WARMING UP"
                  : readiness === "error"
                    ? "ORIGIN OFFLINE"
                    : "HYDRATING"}
            </span>
          </div>

          <div className="snapshot-chip" data-testid="integrity-chip">
            <span className={integrityDot} aria-hidden="true" />
            <span>
              {integrityBroken
                ? `TAMPER AT SEQ #${corruptedSeq ?? "?"}`
                : "CHAIN INTACT"}
            </span>
          </div>

          <div className="snapshot-chip" data-testid="head-seq-chip">
            <span>
              HEAD #{headSeq} · {truncateHash(headHash, 8, 6)}
            </span>
          </div>

          <button
            type="button"
            className="btn-obsidian btn-obsidian--primary"
            onClick={onVerifyChain}
            disabled={readiness !== "ready" || busyAction !== null}
            data-testid="btn-verify-chain"
          >
            <ShieldCheck size={14} strokeWidth={1.75} aria-hidden="true" />
            <span>
              {busyAction === "verify" ? "Verifying..." : "Verify Genesis-to-Head"}
            </span>
          </button>

          {integrityBroken ? (
            <button
              type="button"
              className="btn-obsidian btn-obsidian--verified"
              onClick={onRestoreClean}
              disabled={busyAction !== null}
              data-testid="btn-restore-clean"
            >
              <RotateCcw size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>
                {busyAction === "restore" ? "Restoring..." : "Restore Clean State"}
              </span>
            </button>
          ) : (
            <button
              type="button"
              className="btn-obsidian btn-obsidian--danger"
              onClick={onSimulateTamper}
              disabled={
                readiness !== "ready" || headSeq === 0 || busyAction !== null
              }
              data-testid="btn-simulate-tamper"
            >
              <ShieldAlert size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>
                {busyAction === "tamper"
                  ? "Flipping 1 Bit..."
                  : "Simulate 1-Bit Tamper"}
              </span>
            </button>
          )}

          <button
            type="button"
            className="btn-obsidian"
            onClick={onRefresh}
            disabled={busyAction !== null}
            aria-label="Refresh snapshot"
            data-testid="btn-refresh-snapshot"
          >
            <RefreshCw size={14} strokeWidth={1.75} aria-hidden="true" />
            <span>Refresh</span>
          </button>
        </div>
      </div>
    </header>
  );
}
