.PHONY: help eval-selftest eval-fast eval-contract eval-ui eval-all

PYTHON ?= python3
AEL ?= $(shell if [ -x "$(HOME)/.local/bin/ael" ]; then echo "$(HOME)/.local/bin/ael"; else echo ael; fi)
E2E_PYTHON ?= $(shell $(PYTHON) -c "import playwright" >/dev/null 2>&1 && echo "$(PYTHON)" || echo "uv run --with playwright $(PYTHON)")

help:
	@echo "my-note Verification & Eval Harness (Layer 3 Deterministic Ceiling)"
	@echo "  make eval-selftest  Tier 0 (<3s):   Mutant self-tests for static & golden verifiers"
	@echo "  make eval-fast      Tier 0 (<15s):  Selftest + architecture/budget guards + fmt + regression seeds"
	@echo "  make eval-contract  Tier 1 (<90s):  Proptest + M1/M2 DST + CLI golden + web & workerd contract suites"
	@echo "  make eval-ui        Tier 1 (<120s): Real daemon + wrangler dev + Capsule, SEC-06/08/09, SEC-MT-04 & PWA geometry"
	@echo "  make eval-all       Full local gate (eval-contract + eval-ui)"

eval-selftest:
	$(PYTHON) scripts/classify-ci-paths.py --selftest
	$(PYTHON) scripts/check-context.py --selftest
	$(PYTHON) scripts/check-architecture.py --selftest
	./evals/ux/run_ux_eval.sh --selftest
	@if grep -q -- '--selftest' evals/golden/run_golden.py; then \
		./evals/golden/run_golden.sh --selftest; \
	fi

eval-fast: eval-selftest
	$(PYTHON) scripts/check-context.py
	$(PYTHON) scripts/check-architecture.py
	./evals/ux/run_ux_eval.sh
	$(AEL) --no-daemon check --strict $(AEL_FLAGS)
	cargo fmt --all -- --check
	(cd crates/mynote-desktop && cargo fmt --check)
	cargo test -p mynote-core replay_all_active_regression_seeds_from_evals

eval-contract: eval-fast
	pnpm --dir web typecheck && pnpm --dir web test
	pnpm --dir web build:pwa
	pnpm --dir cloud-cf typecheck && pnpm --dir cloud-cf test
	pnpm --dir cloud-share typecheck && pnpm --dir cloud-share test
	cargo clippy --workspace --all-targets -- -D warnings
	(cd crates/mynote-desktop && cargo clippy --all-targets -- -D warnings)
	(cd crates/mynote-desktop && cargo test --locked --test ux_contract --test typography_contract --test share_ui_contract --test share_entry_and_setup_ux --test focus_mode_ux)
	MYNOTE_DST_SEEDS=$${MYNOTE_DST_SEEDS:-100} cargo test --workspace
	cargo check -p mynote-core --no-default-features
	cargo check -p mynote-core --target wasm32-unknown-unknown
	cargo check -p mynote-wasm --target wasm32-unknown-unknown --no-default-features --features pwa
	cargo build --bin mynote
	./evals/golden/run_golden.sh

eval-ui:
	pnpm --dir web build:pwa
	cargo build --bin mynote
	$(PYTHON) tests/e2e/test_m2_cli_pty_vault_shred.py
	$(E2E_PYTHON) tests/e2e/test_d12_html_capsule.py
	$(E2E_PYTHON) tests/e2e/test_m2_sec08_mobile_webkit.py
	$(E2E_PYTHON) tests/e2e/test_m3_pwa_sec06_pele_webkit.py
	$(E2E_PYTHON) tests/e2e/test_m4_pwa_clip_sec08_sec09.py
	$(E2E_PYTHON) tests/e2e/test_m6_pwa_devices_revocation.py
	$(E2E_PYTHON) tests/e2e/test_m6_pwa_multitenant_sec_mt04.py
	$(E2E_PYTHON) tests/e2e/test_ui_pwa_webkit_geometry.py

eval-all: eval-contract eval-ui
