export const BASE_SEPOLIA_USDC_CONTRACT =
  "0x036CbD53842c5426634e7929541eC2318f3dCF7e";
export const USDC_TRANSFER_TOPIC0 =
  "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";

// Verified 4-endpoint keyless Base-Sepolia RPC ring (strict order; drpc.org banned).
export const BASE_SEPOLIA_RPC_RING = [
  "https://base-sepolia-rpc.publicnode.com",
  "https://sepolia.base.org",
  "https://base-sepolia.gateway.tenderly.co",
  "https://base-sepolia.api.onfinality.io/public",
] as const;

export const MAX_USDC_TRANSFERS = 50;
export const FINALIZED_OFFSET_BLOCKS = 12;
export const WINDOW_LOOKBACK_BLOCKS = 161; // [latest - 161, latest - 12] (strictly 150 inclusive blocks)

export interface UsdcTransferRecord {
  tx_hash: string;
  block_number: number;
  block_hash: string;
  from: string;
  to: string;
  amount_usdc: string;
  basescan_url: string;
  status: "FINALIZED" | "REORG_DETECTED";
}

export interface UsdcStreamPayload {
  network: "base-sepolia";
  contract: string;
  window_blocks: { from: number; to: number };
  rpc_used: string;
  reorg_detected: boolean;
  transfers: Array<{
    tx_hash: string;
    block_number: number;
    from: string;
    to: string;
    amount_usdc: string;
    basescan_url: string;
    status: "FINALIZED" | "REORG_DETECTED";
  }>;
}

export const SEEDED_BASE_SEPOLIA_TRANSFERS: readonly UsdcTransferRecord[] = [
  {
    tx_hash:
      "0x91e0c7efdbacf9a41355b7c90c2733dce876add10460ef94417c0796261dd838",
    block_number: 75629270,
    block_hash:
      "0x3e41573ffa7db11c4f96d40355d5ed9615dc3ed42f04ea4f3d8e48eca86da7e6",
    from: "0xfaec9cdc3ef75713b48f46057b98ba04885e3391",
    to: "0xace45fb630d22a8369db3fac02c1b03172d0bb41",
    amount_usdc: "20.000000",
    basescan_url:
      "https://sepolia.basescan.org/tx/0x91e0c7efdbacf9a41355b7c90c2733dce876add10460ef94417c0796261dd838",
    status: "FINALIZED",
  },
  {
    tx_hash:
      "0xfc4e0586c0fae28ea927dd149b446adba130ebe9d9893d4a3b7f2009c5b4ab8b",
    block_number: 75629268,
    block_hash:
      "0xaff009a238720d4d3d98d7319f16ff20ec29b3b3afa1a3514c699bf395f2233d",
    from: "0xd0d258795858c67e874da38515f8813a21aa921c",
    to: "0x2f8579db1d4f57de1e89c61af7d439df484baf7c",
    amount_usdc: "4.370000",
    basescan_url:
      "https://sepolia.basescan.org/tx/0xfc4e0586c0fae28ea927dd149b446adba130ebe9d9893d4a3b7f2009c5b4ab8b",
    status: "FINALIZED",
  },
  {
    tx_hash:
      "0x01e7315e120e087d4639cf556d238d47277b966df7c7503ff28996355085adb9",
    block_number: 75629260,
    block_hash:
      "0x93dda9f1478b04c22af814013bff57718cfc1c9d803b83e804c871099a29e78d",
    from: "0xff949e43a36c86ecec445b23dcf046a9d4e67605",
    to: "0xbb7bc0b596d471b34f2770e95f93f0ab9596a649",
    amount_usdc: "0.001000",
    basescan_url:
      "https://sepolia.basescan.org/tx/0x01e7315e120e087d4639cf556d238d47277b966df7c7503ff28996355085adb9",
    status: "FINALIZED",
  },
];

export function formatUsdcUnits(rawHexOrDec: string): string {
  try {
    const val = BigInt(rawHexOrDec || "0");
    const whole = val / 1_000_000n;
    const frac = (val % 1_000_000n).toString().padStart(6, "0");
    return `${whole.toString()}.${frac}`;
  } catch {
    return "0.000000";
  }
}

function topicToAddress(topic: string | undefined): string {
  if (!topic || topic.length < 42) {
    return "0x0000000000000000000000000000000000000000";
  }
  return `0x${topic.slice(-40).toLowerCase()}`;
}

interface RawRpcLog {
  transactionHash?: string;
  blockNumber?: string;
  blockHash?: string;
  topics?: string[];
  data?: string;
}

async function jsonRpcCall<T>(
  rpcUrl: string,
  method: string,
  params: unknown[],
  fetchImpl: typeof fetch,
  timeoutMs = 3500,
): Promise<T> {
  const resp = await fetchImpl(rpcUrl, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!resp.ok) {
    await resp.body?.cancel().catch(() => {});
    throw new Error(`RPC HTTP ${resp.status}`);
  }
  const data = (await resp.json()) as { result?: T; error?: { message?: string } };
  if (data.error || data.result === undefined) {
    throw new Error(data.error?.message ?? "RPC error");
  }
  return data.result;
}

export async function fetchBaseSepoliaUsdcWindow(
  fetchImpl: typeof fetch = globalThis.fetch,
  rpcRing: readonly string[] = BASE_SEPOLIA_RPC_RING,
): Promise<{
  rpcUsed: string;
  fromBlock: number;
  toBlock: number;
  transfers: UsdcTransferRecord[];
} | null> {
  for (const rpcUrl of rpcRing) {
    if (rpcUrl.includes("drpc.org")) {
      continue;
    }
    try {
      const latestHex = await jsonRpcCall<string>(
        rpcUrl,
        "eth_blockNumber",
        [],
        fetchImpl,
      );
      const latest = Number.parseInt(latestHex, 16);
      if (!Number.isFinite(latest) || latest <= 0) {
        continue;
      }

      const toBlock = Math.max(0, latest - FINALIZED_OFFSET_BLOCKS);
      const fromBlock = Math.max(0, latest - WINDOW_LOOKBACK_BLOCKS);

      const logs = await jsonRpcCall<RawRpcLog[]>(
        rpcUrl,
        "eth_getLogs",
        [
          {
            address: BASE_SEPOLIA_USDC_CONTRACT,
            topics: [USDC_TRANSFER_TOPIC0],
            fromBlock: `0x${fromBlock.toString(16)}`,
            toBlock: `0x${toBlock.toString(16)}`,
          },
        ],
        fetchImpl,
      );

      const parsed: UsdcTransferRecord[] = [];
      for (const log of Array.isArray(logs) ? logs : []) {
        const txHash = (log.transactionHash ?? "").toLowerCase();
        const blockHash = (log.blockHash ?? "").toLowerCase();
        const blockNum = log.blockNumber ? Number.parseInt(log.blockNumber, 16) : 0;
        if (!txHash || !Number.isFinite(blockNum)) continue;
        const topics = Array.isArray(log.topics) ? log.topics : [];
        parsed.push({
          tx_hash: txHash,
          block_number: blockNum,
          block_hash: blockHash,
          from: topicToAddress(topics[1]),
          to: topicToAddress(topics[2]),
          amount_usdc: formatUsdcUnits(log.data ?? "0x0"),
          basescan_url: `https://sepolia.basescan.org/tx/${txHash}`,
          status: "FINALIZED",
        });
      }

      return {
        rpcUsed: rpcUrl,
        fromBlock,
        toBlock,
        transfers: parsed.slice(-MAX_USDC_TRANSFERS).reverse(),
      };
    } catch {
      // Fail over cleanly to the next RPC endpoint in the ring.
    }
  }

  return null;
}

export function toPublicUsdcStreamPayload(
  records: readonly UsdcTransferRecord[],
  windowBlocks: { from: number; to: number },
  rpcUsed: string,
  reorgDetected: boolean,
): UsdcStreamPayload {
  return {
    network: "base-sepolia",
    contract: BASE_SEPOLIA_USDC_CONTRACT,
    window_blocks: windowBlocks,
    rpc_used: rpcUsed,
    reorg_detected: reorgDetected,
    transfers: records.slice(0, MAX_USDC_TRANSFERS).map((r) => ({
      tx_hash: r.tx_hash,
      block_number: r.block_number,
      from: r.from,
      to: r.to,
      amount_usdc: r.amount_usdc,
      basescan_url: r.basescan_url,
      status: r.status,
    })),
  };
}
