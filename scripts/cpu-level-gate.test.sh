#!/usr/bin/env bash
# Tests for cpu-level-gate.sh, written before the gate was trusted on a real binary.
#
# Deterministic fixtures compiled here, no companion needed: a v1 object (plain x86-64) must
# pass; a v3 object (-march=x86-64-v3, autovectorised to AVX2) and a v4 object (an explicit
# AVX-512 intrinsic) must fail. The fixtures carry no run-time CPU dispatch, so the gate runs
# in --native scope (every instruction counts). The Go and Rust-scoped paths are proven
# separately against the real companions in the round's report.
#
# Exit: 0 all assertions held · 1 a gate verdict was wrong · 2 a tool is missing.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
gate="${here}/cpu-level-gate.sh"
command -v gcc >/dev/null || { echo "test: gcc not found" >&2; exit 2; }

tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT

# A loop the compiler vectorises, so -march=v3 yields AVX2 (%ymm) in generated code.
cat >"${tmp}/work.c" <<'EOF'
#include <stddef.h>
void sum(float *restrict a, const float *restrict b, size_t n) {
	for (size_t i = 0; i < n; i++) a[i] += b[i] * 2.0f;
}
int main(void) { return 0; }
EOF
# A v4 fixture: one explicit AVX-512 intrinsic, so %zmm is certain.
cat >"${tmp}/avx512.c" <<'EOF'
#include <immintrin.h>
__attribute__((target("avx512f")))
void scale(float *a) { _mm512_storeu_ps(a, _mm512_mul_ps(_mm512_loadu_ps(a), _mm512_set1_ps(2.0f))); }
int main(void) { return 0; }
EOF

gcc -O2 -march=x86-64      -o "${tmp}/bin-v1" "${tmp}/work.c"
gcc -O2 -march=x86-64-v3   -o "${tmp}/bin-v3" "${tmp}/work.c"
gcc -O2 -mavx512f          -o "${tmp}/bin-v4" "${tmp}/avx512.c"

fail=0
check() { # <description> <expected-rc> <binary>
	local desc="$1" want="$2" b="$3" got=0
	"${gate}" --level v1 --lang native "${b}" >/dev/null 2>&1 || got=$?
	if [[ "${got}" == "${want}" ]]; then
		echo "ok   - ${desc} (rc=${got})"
	else
		echo "FAIL - ${desc}: expected rc=${want}, got rc=${got}" >&2
		fail=1
	fi
}

check "a v1 binary passes the v1 gate" 0 "${tmp}/bin-v1"
check "a v3 (AVX2) binary fails the v1 gate" 1 "${tmp}/bin-v3"
check "a v4 (AVX-512) binary fails the v1 gate" 1 "${tmp}/bin-v4"

# A stripped Rust-scope scan with no symbols is a usage error (rc 2), not a false pass.
strip -s "${tmp}/bin-v1" -o "${tmp}/bin-v1-stripped"
got=0; "${gate}" --level v1 --lang rust "${tmp}/bin-v1-stripped" >/dev/null 2>&1 || got=$?
if [[ "${got}" == 2 ]]; then echo "ok   - a stripped binary under --rust is a usage error (rc=2)"; else echo "FAIL - stripped --rust: expected rc=2, got rc=${got}" >&2; fail=1; fi

exit "${fail}"
