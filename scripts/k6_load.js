import http from "k6/http";
import { check } from "k6";

export const options = {
  vus: 8,
  duration: "10s",
  thresholds: {
    http_req_failed: ["rate<0.01"],
    http_req_duration: ["p(95)<50"],
  },
};

const BASE_URL = __ENV.BASE_URL || "http://127.0.0.1:8081";

const EU_VIDA_INVOICE = JSON.stringify({
  customization_id: "urn:cen.eu:en16931:2017#compliant#urn:eu:vida:drr:1.0",
  profile_id: "urn:eu:vida:drr:billing:1.0",
  invoice_id: "VIDA-SYNTH-2026-0101",
  issue_date: "2026-12-15",
  currency: "EUR",
  supplier: {
    endpoint_id: "9930DE123456789",
    scheme_id: "9930",
    vat_id: "DE123456789",
    name: "Rhein Sandbox Compute GmbH",
  },
  customer: {
    endpoint_id: "9957FR98765432101",
    scheme_id: "9957",
    vat_id: "FR98765432101",
    name: "Seine Audit Systems SAS",
  },
  payment_means_code: "58",
  tax_total: {
    tax_amount: "0.00",
    subtotals: [
      {
        taxable_amount: "2400.00",
        tax_amount: "0.00",
        category_code: "AE",
        percent: "0",
        exemption_reason_code: "VATEX-EU-AE",
      },
    ],
  },
  monetary_total: {
    line_extension_amount: "2400.00",
    tax_exclusive_amount: "2400.00",
    tax_inclusive_amount: "2400.00",
    payable_amount: "2400.00",
  },
  lines: [
    {
      id: "1",
      quantity: "12",
      unit_price: "200.00",
      line_extension_amount: "2400.00",
      tax_category_code: "AE",
      tax_percent: "0",
    },
  ],
});

const JSON_HEADERS = { "Content-Type": "application/json" };

export default function () {
  const snapshotRes = http.get(`${BASE_URL}/api/snapshot`);
  check(snapshotRes, {
    "GET /api/snapshot is 200": (r) => r.status === 200,
  });

  const entryPayload = JSON.stringify({
    idempotency_key: `k6-${__VU}-${__ITER}-${Date.now()}`,
    source_service: "k6-load",
    correlation_id: `k6-corr-${__VU}-${__ITER}`,
    lines: [
      {
        account_code: "1000:Cash",
        direction: "DEBIT",
        amount_cents: 12500,
        currency: "EUR",
      },
      {
        account_code: "4000:Revenue",
        direction: "CREDIT",
        amount_cents: 12500,
        currency: "EUR",
      },
    ],
    metadata: { vu: __VU, iter: __ITER },
  });

  const appendRes = http.post(`${BASE_URL}/api/v1/entries`, entryPayload, {
    headers: JSON_HEADERS,
  });
  check(appendRes, {
    "POST /api/v1/entries is 201 or 200": (r) =>
      r.status === 201 || r.status === 200,
  });

  const verifyRes = http.get(`${BASE_URL}/api/v1/verify`);
  check(verifyRes, {
    "GET /api/v1/verify is valid": (r) =>
      r.status === 200 && r.json("valid") === true,
  });

  const validatePayload = JSON.stringify({
    format: "json",
    profile: "eu_vida",
    payload: EU_VIDA_INVOICE,
    commit_to_ledger: false,
  });

  const validateRes = http.post(
    `${BASE_URL}/api/v1/validate`,
    validatePayload,
    { headers: JSON_HEADERS }
  );
  check(validateRes, {
    "POST /api/v1/validate is valid": (r) =>
      r.status === 200 && r.json("valid") === true,
  });
}
