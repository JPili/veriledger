"use client";

import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  ArrowLeftRight,
  Cpu,
  FileCheck2,
  History,
  Link2,
} from "lucide-react";
import {
  ApiClientError,
  MAX_WARMUP_ATTEMPTS,
  appendEntry,
  pollSnapshotStep,
  resetTamper,
  simulateTamper,
  subscribeDemoRuntime,
  subscribeOriginWarmup,
  triggerWarmupRetryNow,
  verifyChain,
  type OriginWarmupState,
} from "@/lib/api";
import type {
  AccountBalance,
  DemoRuntimeMode,
  EntryLine,
  FixtureSummary,
  LedgerEntry,
  OtelSpanRecord,
  SimulateTamperResponse,
  ValidateInvoiceResponse,
  VerifyChainResponse,
} from "@/lib/types";
import { CrossRailUsdcPanel } from "@/components/CrossRailUsdcPanel";
import { FooterNotice } from "@/components/FooterNotice";
import { FormalWasmPanel } from "@/components/FormalWasmPanel";
import { InvariantMatrix } from "@/components/InvariantMatrix";
import { InvoiceValidatorSandbox } from "@/components/InvoiceValidatorSandbox";
import { MerkleChainExplorer } from "@/components/MerkleChainExplorer";
import { OperationalHeader } from "@/components/OperationalHeader";
import { ReplayWorkbench } from "@/components/ReplayWorkbench";
import { TraceWaterfall } from "@/components/TraceWaterfall";
import { WarmingBanner } from "@/components/WarmingBanner";

type TabId = "ledger" | "replay" | "validator" | "crossrail" | "formal" | "traces";

const TAB_ORDER: readonly TabId[] = [
  "ledger",
  "replay",
  "validator",
  "crossrail",
  "formal",
  "traces",
];

export default function VeriLedgerExplorerPage() {
  const [activeTab, setActiveTab] = useState<TabId>("ledger");
  const [readiness, setReadiness] = useState<
    "loading" | "warming_up" | "ready" | "error"
  >("loading");
  const [warmingPhase, setWarmingPhase] = useState("rehydrating");
  const [initialWarmingMs, setInitialWarmingMs] = useState(3000);
  const [countdownMs, setCountdownMs] = useState(3000);
  const [retryAttempt, setRetryAttempt] = useState(0);
  const [actionWarmup, setActionWarmup] = useState<OriginWarmupState>({
    active: false,
    phase: "",
    retryAfterMs: 0,
    attempt: 0,
    endpoint: "",
  });
  const [actionWarmupCountdownMs, setActionWarmupCountdownMs] = useState(0);

  const [headSeq, setHeadSeq] = useState(0);
  const [headHash, setHeadHash] = useState("0".repeat(64));
  const [chainValid, setChainValid] = useState(true);
  const [tamperActive, setTamperActive] = useState(false);

  const [entries, setEntries] = useState<LedgerEntry[]>([]);
  const [balances, setBalances] = useState<AccountBalance[]>([]);
  const [recentTraces, setRecentTraces] = useState<OtelSpanRecord[]>([]);
  const [fixtures, setFixtures] = useState<FixtureSummary[]>([]);

  const [verifyResult, setVerifyResult] = useState<VerifyChainResponse | null>(
    null
  );
  const [tamperResult, setTamperResult] =
    useState<SimulateTamperResponse | null>(null);
  const [lastValidation, setLastValidation] =
    useState<ValidateInvoiceResponse | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [demoRuntime, setDemoRuntime] =
    useState<DemoRuntimeMode>("live-origin");
  const [fallbackReason, setFallbackReason] = useState<string | null>(null);

  const retryTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tickTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const tabRefs = useRef<Partial<Record<TabId, HTMLButtonElement | null>>>({});

  const handleTabKeyDown = (
    e: React.KeyboardEvent<HTMLButtonElement>,
    idx: number
  ) => {
    let nextIdx: number | null = null;
    if (e.key === "ArrowRight") {
      nextIdx = (idx + 1) % TAB_ORDER.length;
    } else if (e.key === "ArrowLeft") {
      nextIdx = (idx - 1 + TAB_ORDER.length) % TAB_ORDER.length;
    } else if (e.key === "Home") {
      nextIdx = 0;
    } else if (e.key === "End") {
      nextIdx = TAB_ORDER.length - 1;
    }
    if (nextIdx !== null) {
      e.preventDefault();
      const nextTab = TAB_ORDER[nextIdx];
      setActiveTab(nextTab);
      tabRefs.current[nextTab]?.focus();
    }
  };

  const clearTimers = useCallback(() => {
    if (retryTimerRef.current) {
      clearTimeout(retryTimerRef.current);
      retryTimerRef.current = null;
    }
    if (tickTimerRef.current) {
      clearInterval(tickTimerRef.current);
      tickTimerRef.current = null;
    }
  }, []);

  const hydrateSnapshot = useCallback(
    async (attempt = 0) => {
      await pollSnapshotStep(
        attempt,
        {
          clearTimers,
          onWarmingUp: ({ phase, waitMs, attempt: currentAttempt }) => {
            setReadiness("warming_up");
            setWarmingPhase(phase);
            setInitialWarmingMs(waitMs);
            setCountdownMs(waitMs);
            setRetryAttempt(currentAttempt);

            tickTimerRef.current = setInterval(() => {
              setCountdownMs((prev) => Math.max(0, prev - 100));
            }, 100);
          },
          scheduleRetry: (nextAttempt, waitMs) => {
            retryTimerRef.current = setTimeout(() => {
              void hydrateSnapshot(nextAttempt);
            }, waitMs);
          },
          onExhausted: (message) => {
            setReadiness("error");
            setActionError(message);
          },
          onReady: async (snap) => {
            setReadiness("ready");
            setActionError(null);
            setHeadSeq(snap.head_seq);
            setHeadHash(snap.head_hash);
            setChainValid(snap.chain_valid);
            setTamperActive(snap.tamper_active);
            setEntries(snap.entries || []);
            setBalances(snap.balances || []);
            setRecentTraces(snap.recent_traces || []);
            setFixtures(snap.fixtures || []);

            if (!snap.chain_valid || snap.tamper_active) {
              try {
                const v = await verifyChain();
                setVerifyResult(v);
              } catch {
                // Keep snapshot tamper state if verify call races.
              }
            }
          },
          onError: (err) => {
            setReadiness("error");
            setActionError(
              err instanceof ApiClientError
                ? `${err.code}: ${err.message}`
                : err instanceof Error
                  ? err.message
                  : "Unable to reach VeriLedger API"
            );
          },
        },
        MAX_WARMUP_ATTEMPTS
      );
    },
    [clearTimers]
  );

  useEffect(() => {
    void hydrateSnapshot(0);
    return () => clearTimers();
  }, [hydrateSnapshot, clearTimers]);

  useEffect(() => {
    return subscribeDemoRuntime((info) => {
      setDemoRuntime(info.runtime);
      setFallbackReason(info.fallbackReason);
    });
  }, []);

  useEffect(() => {
    let tick: ReturnType<typeof setInterval> | null = null;
    const unsubscribe = subscribeOriginWarmup((state) => {
      setActionWarmup(state);
      if (tick) {
        clearInterval(tick);
        tick = null;
      }
      if (state.active) {
        setActionWarmupCountdownMs(state.retryAfterMs);
        tick = setInterval(() => {
          setActionWarmupCountdownMs((prev) => Math.max(0, prev - 100));
        }, 100);
      } else {
        setActionWarmupCountdownMs(0);
      }
    });
    return () => {
      unsubscribe();
      if (tick) clearInterval(tick);
    };
  }, []);

  const handleVerifyChain = async () => {
    setBusyAction("verify");
    setActionError(null);
    try {
      const v = await verifyChain();
      setVerifyResult(v);
      setChainValid(v.valid);
      setHeadSeq(v.head_seq);
      setHeadHash(v.head_hash);
      setActiveTab("ledger");
    } catch (err) {
      setActionError(
        err instanceof ApiClientError
          ? `${err.code}: ${err.message}`
          : "Verification failed"
      );
    } finally {
      setBusyAction(null);
    }
  };

  const handleSimulateTamper = async (seq?: number) => {
    setBusyAction("tamper");
    setActionError(null);
    try {
      const sim = await simulateTamper(seq);
      setTamperResult(sim);
      setTamperActive(true);
      setChainValid(false);
      const v = await verifyChain();
      setVerifyResult(v);
      await hydrateSnapshot(0);
      setActiveTab("ledger");
    } catch (err) {
      setActionError(
        err instanceof ApiClientError
          ? `${err.code}: ${err.message}`
          : "Tamper simulation failed"
      );
    } finally {
      setBusyAction(null);
    }
  };

  const handleRestoreClean = async () => {
    setBusyAction("restore");
    setActionError(null);
    try {
      const v = await resetTamper();
      setTamperResult(null);
      setTamperActive(false);
      setChainValid(v.valid);
      setVerifyResult(v);
      await hydrateSnapshot(0);
    } catch (err) {
      setActionError(
        err instanceof ApiClientError
          ? `${err.code}: ${err.message}`
          : "Restore failed"
      );
    } finally {
      setBusyAction(null);
    }
  };

  const handleAppendEntry = async (input: {
    idempotency_key: string;
    source_service: string;
    correlation_id: string;
    lines: EntryLine[];
  }) => {
    setBusyAction("append");
    setActionError(null);
    try {
      await appendEntry(input);
      const v = await verifyChain();
      setVerifyResult(v);
      await hydrateSnapshot(0);
    } finally {
      setBusyAction(null);
    }
  };

  const maxOffset = useMemo(() => {
    let max: number | null = null;
    for (const entry of entries) {
      if (
        entry.kafka_offset !== null &&
        entry.kafka_offset !== undefined &&
        (max === null || entry.kafka_offset > max)
      ) {
        max = entry.kafka_offset;
      }
    }
    return max;
  }, [entries]);

  const corruptedSeq =
    verifyResult && !verifyResult.valid
      ? verifyResult.corrupted_seq ?? tamperResult?.tampered_seq ?? null
      : tamperResult?.tampered_seq ?? null;

  return (
    <div className="page-shell">
      <OperationalHeader
        readiness={readiness}
        demoRuntime={demoRuntime}
        fallbackReason={fallbackReason}
        headSeq={headSeq}
        headHash={headHash}
        chainValid={chainValid}
        tamperActive={tamperActive}
        corruptedSeq={corruptedSeq}
        busyAction={busyAction}
        onVerifyChain={() => void handleVerifyChain()}
        onSimulateTamper={() => void handleSimulateTamper()}
        onRestoreClean={() => void handleRestoreClean()}
        onRefresh={() => void hydrateSnapshot(0)}
      />

      <main id="main-workbench" className="workspace">
        {readiness === "warming_up" ? (
          <WarmingBanner
            phase={warmingPhase}
            countdownMs={countdownMs}
            initialMs={initialWarmingMs}
            retryAttempt={retryAttempt}
            onRetryNow={() => void hydrateSnapshot(retryAttempt + 1)}
          />
        ) : actionWarmup.active ? (
          <WarmingBanner
            phase={actionWarmup.phase || "origin_waking"}
            countdownMs={actionWarmupCountdownMs}
            initialMs={actionWarmup.retryAfterMs || 3000}
            retryAttempt={actionWarmup.attempt}
            endpoint={actionWarmup.endpoint}
            onRetryNow={() => triggerWarmupRetryNow()}
          />
        ) : null}

        {actionError && (
          <div
            className="inline-alert inline-alert--error"
            role="alert"
            data-testid="global-error-banner"
          >
            <span>{actionError}</span>
            <div style={{ display: "flex", gap: "0.5rem" }}>
              {readiness === "error" && (
                <button
                  type="button"
                  className="btn btn-compact"
                  data-testid="btn-retry-snapshot"
                  onClick={() => void hydrateSnapshot(0)}
                >
                  Retry Snapshot
                </button>
              )}
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => setActionError(null)}
              >
                Dismiss
              </button>
            </div>
          </div>
        )}

        <InvariantMatrix
          readiness={readiness}
          headSeq={headSeq}
          chainValid={chainValid}
          tamperActive={tamperActive}
          entries={entries}
          verifyResult={verifyResult}
          lastValidation={lastValidation}
        />

        <div
          className="tab-bar"
          role="tablist"
          aria-label="VeriLedger workbench views"
        >
          <button
            ref={(el) => {
              tabRefs.current.ledger = el;
            }}
            type="button"
            role="tab"
            id="tab-ledger"
            aria-selected={activeTab === "ledger"}
            tabIndex={activeTab === "ledger" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("ledger")}
            onKeyDown={(e) => handleTabKeyDown(e, 0)}
            data-testid="tab-ledger"
          >
            <Link2 size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>Ledger &amp; Tamper</span>
          </button>

          <button
            ref={(el) => {
              tabRefs.current.replay = el;
            }}
            type="button"
            role="tab"
            id="tab-replay"
            aria-selected={activeTab === "replay"}
            tabIndex={activeTab === "replay" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("replay")}
            onKeyDown={(e) => handleTabKeyDown(e, 1)}
            data-testid="tab-replay"
          >
            <History size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>Point-in-Time Replay</span>
          </button>

          <button
            ref={(el) => {
              tabRefs.current.validator = el;
            }}
            type="button"
            role="tab"
            id="tab-validator"
            aria-selected={activeTab === "validator"}
            tabIndex={activeTab === "validator" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("validator")}
            onKeyDown={(e) => handleTabKeyDown(e, 2)}
            data-testid="tab-validator"
          >
            <FileCheck2 size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>Invoice Validator</span>
          </button>

          <button
            ref={(el) => {
              tabRefs.current.crossrail = el;
            }}
            type="button"
            role="tab"
            id="tab-crossrail"
            aria-selected={activeTab === "crossrail"}
            tabIndex={activeTab === "crossrail" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("crossrail")}
            onKeyDown={(e) => handleTabKeyDown(e, 3)}
            data-testid="tab-crossrail"
          >
            <ArrowLeftRight size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>ISO 20022 &amp; USDC</span>
          </button>

          <button
            ref={(el) => {
              tabRefs.current.formal = el;
            }}
            type="button"
            role="tab"
            id="tab-formal"
            aria-selected={activeTab === "formal"}
            tabIndex={activeTab === "formal" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("formal")}
            onKeyDown={(e) => handleTabKeyDown(e, 4)}
            data-testid="tab-formal"
          >
            <Cpu size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>Kani &amp; WASM</span>
          </button>

          <button
            ref={(el) => {
              tabRefs.current.traces = el;
            }}
            type="button"
            role="tab"
            id="tab-traces"
            aria-selected={activeTab === "traces"}
            tabIndex={activeTab === "traces" ? 0 : -1}
            className="tab-btn"
            onClick={() => setActiveTab("traces")}
            onKeyDown={(e) => handleTabKeyDown(e, 5)}
            data-testid="tab-traces"
          >
            <Activity size={15} strokeWidth={1.75} aria-hidden="true" />
            <span>Trace Waterfall</span>
          </button>
        </div>

        {activeTab === "ledger" && (
          <div role="tabpanel" aria-labelledby="tab-ledger">
            <MerkleChainExplorer
              loading={readiness === "loading"}
              entries={entries}
              balances={balances}
              verifyResult={verifyResult}
              tamperResult={tamperResult}
              tamperActive={tamperActive}
              busyAction={busyAction}
              onSelectTamperSeq={(seq) => void handleSimulateTamper(seq)}
              onRestoreClean={() => void handleRestoreClean()}
              onVerifyChain={() => void handleVerifyChain()}
              onAppendEntry={handleAppendEntry}
            />
          </div>
        )}

        {activeTab === "replay" && (
          <div role="tabpanel" aria-labelledby="tab-replay">
            <ReplayWorkbench headSeq={headSeq} maxOffset={maxOffset} />
          </div>
        )}

        {activeTab === "validator" && (
          <div role="tabpanel" aria-labelledby="tab-validator">
            <InvoiceValidatorSandbox
              initialFixtures={fixtures}
              tamperActive={tamperActive}
              onValidationResult={(res) => setLastValidation(res)}
              onCommittedEntry={() => {
                void hydrateSnapshot(0);
              }}
            />
          </div>
        )}

        {activeTab === "crossrail" && (
          <div role="tabpanel" aria-labelledby="tab-crossrail">
            <CrossRailUsdcPanel />
          </div>
        )}

        {activeTab === "formal" && (
          <div role="tabpanel" aria-labelledby="tab-formal">
            <FormalWasmPanel entries={entries} />
          </div>
        )}

        {activeTab === "traces" && (
          <div role="tabpanel" aria-labelledby="tab-traces">
            <TraceWaterfall initialSpans={recentTraces} />
          </div>
        )}
      </main>

      <FooterNotice />
    </div>
  );
}
