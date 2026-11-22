# One command runs every gate: `make check`.
# The compiler half (`check-build`) runs on bentoo-lab through `lab check`; the
# scanners run wherever their binary is installed and are skipped, loudly, where not.

CARGO ?= cargo
FEATURES := --features test-support

.PHONY: check check-build fmt clippy test release audit gitleaks

check: check-build audit gitleaks

check-build: fmt clippy test release

fmt:
	$(CARGO) fmt --check

# Twice: the release shape (no test-support) must be clean on its own.
clippy:
	$(CARGO) clippy --locked --all-targets -- -D warnings
	$(CARGO) clippy --locked --all-targets $(FEATURES) -- -D warnings

test:
	$(CARGO) test --locked $(FEATURES) --no-fail-fast

release:
	$(CARGO) build --locked --release

audit:
	@if command -v cargo-audit >/dev/null 2>&1; then cargo audit --deny warnings; \
	else echo "SKIPPED: cargo-audit not installed (dependency advisories NOT checked)"; fi

gitleaks:
	@if command -v gitleaks >/dev/null 2>&1; then gitleaks git --no-banner --redact .; \
	else echo "SKIPPED: gitleaks not installed (secrets NOT scanned)"; fi
