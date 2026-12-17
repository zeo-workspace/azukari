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

# Regression fixtures (2026-12-17, from the real v1 companions): v1 instructions whose names
# share a prefix with a v3 one, and tzcnt, must pass; a lone BMI2 pext must fail.
cat >"${tmp}/lookalike.c" <<'EOF'
int main(void) {
	__asm__ volatile("pextrw $1, %%xmm0, %%eax\n\tandnps %%xmm1, %%xmm0\n\ttzcnt %%eax, %%eax" ::: "eax", "xmm0");
	return 0;
}
EOF
cat >"${tmp}/bmi2.c" <<'EOF'
int main(void) { __asm__ volatile("pext %%rax, %%rbx, %%rcx" ::: "rcx"); return 0; }
EOF
gcc -O2 -march=x86-64      -o "${tmp}/bin-look" "${tmp}/lookalike.c"
gcc -O2 -march=x86-64      -o "${tmp}/bin-bmi2" "${tmp}/bmi2.c"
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
check "pextrw, andnps and tzcnt (v1 look-alikes) pass" 0 "${tmp}/bin-look"
check "a lone BMI2 pext fails" 1 "${tmp}/bin-bmi2"

# --allow exempts a named run-time-dispatched function, and only that one.
got=0; "${gate}" --level v1 --lang native --allow '^<scale>$' "${tmp}/bin-v4" >/dev/null 2>&1 || got=$?
if [[ "${got}" == 0 ]]; then echo "ok   - --allow exempts the named dispatched function (rc=0)"; else echo "FAIL - --allow scale: expected rc=0, got rc=${got}" >&2; fail=1; fi
got=0; "${gate}" --level v1 --lang native --allow '^<main>$' "${tmp}/bin-v4" >/dev/null 2>&1 || got=$?
if [[ "${got}" == 1 ]]; then echo "ok   - --allow of another function still fails (rc=1)"; else echo "FAIL - --allow main: expected rc=1, got rc=${got}" >&2; fail=1; fi

# A stripped Rust-scope scan with no symbols is a usage error (rc 2), not a false pass.
strip -s "${tmp}/bin-v1" -o "${tmp}/bin-v1-stripped"
got=0; "${gate}" --level v1 --lang rust "${tmp}/bin-v1-stripped" >/dev/null 2>&1 || got=$?
if [[ "${got}" == 2 ]]; then echo "ok   - a stripped binary under --rust is a usage error (rc=2)"; else echo "FAIL - stripped --rust: expected rc=2, got rc=${got}" >&2; fail=1; fi

exit "${fail}"
