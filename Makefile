export PATH := $(HOME)/.cargo/bin:$(HOME)/.local/bin:$(PATH)
export CARGO_BUILD_JOBS ?= 2

.PHONY: bench test lint build up down

build:
	CARGO_INCREMENTAL=0 cargo build --release --locked --bin veriledger
	cd web && npm run build

test:
	cargo test --all-targets
	cd web && npx tsc --noEmit --strict && npm test
	cd edge && npx tsc --noEmit --strict && npm test

lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cd web && npx tsc --noEmit --strict
	cd edge && npx tsc --noEmit --strict

bench:
	./scripts/bench.sh

up:
	docker compose up --build -d

down:
	docker compose down
