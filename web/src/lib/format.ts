const ZERO_DECIMAL_CURRENCIES = new Set([
  "JPY",
  "KRW",
  "VND",
  "CLP",
  "ISK",
  "UGX",
  "BIF",
  "DJF",
  "GNF",
  "KMF",
  "MGA",
  "PYG",
  "RWF",
  "VUV",
  "XAF",
  "XOF",
  "XPF",
]);

export function isZeroDecimalCurrency(currency: string): boolean {
  return ZERO_DECIMAL_CURRENCIES.has(currency.trim().toUpperCase());
}

/**
 * Formats an exact integer minor-unit amount (cents / yen) without floating-point arithmetic.
 */
export function formatMinorUnits(
  amountMinor: number,
  currency = "USD"
): string {
  const code = currency.trim().toUpperCase() || "USD";
  const sign = amountMinor < 0 ? "-" : "";
  const abs = Math.abs(Math.trunc(amountMinor));

  if (isZeroDecimalCurrency(code)) {
    const grouped = abs.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return `${sign}${grouped} ${code}`;
  }

  const whole = Math.floor(abs / 100);
  const frac = (abs % 100).toString().padStart(2, "0");
  const grouped = whole.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${sign}${grouped}.${frac} ${code}`;
}

export function truncateHash(hash: string, head = 10, tail = 8): string {
  if (!hash) return "0000000000...00000000";
  if (hash.length <= head + tail + 3) return hash;
  return `${hash.slice(0, head)}...${hash.slice(-tail)}`;
}

export function parseNsBigInt(raw: string | number | undefined | null): bigint {
  if (raw === undefined || raw === null) return 0n;
  const text = String(raw).trim();
  if (!text) return 0n;
  const integerPart = text.split(".")[0];
  try {
    return BigInt(integerPart);
  } catch {
    return 0n;
  }
}

export function formatDurationFromNs(durationNs: bigint): string {
  if (durationNs < 1_000n) {
    return `${durationNs.toString()} ns`;
  }
  if (durationNs < 1_000_000n) {
    const tenths = (durationNs * 10n) / 1_000n;
    const whole = tenths / 10n;
    const frac = tenths % 10n;
    return `${whole.toString()}.${frac.toString()} us`;
  }
  const hundredthsMs = (durationNs * 100n) / 1_000_000n;
  const wholeMs = hundredthsMs / 100n;
  const fracMs = (hundredthsMs % 100n).toString().padStart(2, "0");
  return `${wholeMs.toString()}.${fracMs} ms`;
}

export function formatPrettyJson(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

export function formatUtcTimestamp(ts: string): string {
  if (!ts) return "--";
  return ts.replace("T", " ").replace(/(\.\d{3})\d*Z$/, "$1Z");
}
