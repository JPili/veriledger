# Security Policy

## Supported Versions

Security fixes are applied to the `main` branch.

## Reporting a Vulnerability

Please do not open public issues, pull requests, or discussions for suspected security vulnerabilities.

Use GitHub Private Vulnerability Reporting to submit a confidential report directly to the maintainer:

- https://github.com/JPili/veriledger/security/advisories/new

Include a clear description of the affected component (Rust ledger core, Axum REST API, Tonic gRPC service, Kafka outbox relay, e-invoice XML/JSON validator, or Cloudflare Edge Worker), reproduction steps against a local instance, and the observed security impact.

## Scope & Safe Testing

- Test strictly against local or self-hosted instances (`cargo run` or `docker compose up`).
- Do not run automated scanners, fuzzers, or denial-of-service probes against live sandbox deployments (`veriledger-edge.basespan.workers.dev`).
- Public sandboxes operate strictly on synthetic zero-PII fixtures; do not submit real taxpayer IDs, invoices, credentials, or personal data.

## Response Targets

- Initial acknowledgement: within 3 business days.
- Triage and remediation plan: within 7 business days for confirmed issues.
