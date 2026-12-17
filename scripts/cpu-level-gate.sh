#!/usr/bin/env bash
# cpu-level-gate.sh -- refuse a release binary that uses CPU instructions above a declared
# x86-64 microarchitecture level.
#
#     cpu-level-gate.sh --level v1 [--lang auto|go|rust|native] [--allow ERE]... <binary>
#
# Why. DISTROS-COMPANIONS-PROPOSAL §3.1: the companions (kekkai, kyomei, azukari) ship at
# x86-64-v1 so a prebuilt binary runs on every CPU Zeo does, and the level must be *checked*,
# not assumed -- kyomei 0.9.0's tarball was built for v4 and ran only on AVX-512 machines.
#
# How. Two honest signals, one per toolchain:
#
#   Go     `go version -m` records GOAMD64. The gate reads it and refuses a level above the
#          declared one. This is authoritative: the Go toolchain emits nothing above GOAMD64
#          in generated code, and its runtime's higher-ISA kernels are chosen at run time.
#
#   Rust / `--rust` (and `make-bin-release.sh`'s own method): disassemble and refuse any
#   native instruction above the level that sits inside a *compiler-generated* function
#          (a Rust-mangled name, `_R...` v0 or `_ZN...E` legacy). Assembly kernels in std /
#          compiler-builtins that pick an AVX path at run time are fine, because they test
#          the CPU first; compiler-generated code never does. This needs symbols, so the
#          binary must be built unstripped (`--config profile.release.strip=false`).
#          Crate kernels compiled under #[target_feature] and chosen after a CPUID check are
#          Rust-mangled too; a short, commented allowlist names them (aes VAES, memchr x86_64,
#          sha2 SHA-NI), and each match is counted and reported as `allowed_dispatch`.
#          tzcnt is never refused: it runs as bsf on pre-BMI CPUs and LLVM emits it at v1.
#
#   `--native` scans every executable byte with no run-time-dispatch carve-out. Use it only
#          on a controlled binary with no CPU-dispatched kernels (the gate's own fixtures).
#
# Only v1 is implemented as a ceiling today (the companions' target). The level argument is
# kept explicit so a future floor bump is one constant away.
#
# Exit: 0 clean at or below the level · 1 an instruction (or GOAMD64) above it · 2 bad usage
# or a binary the chosen method cannot read (e.g. a stripped Rust binary).
set -euo pipefail

level=v1 lang=auto bin=""
allow=()
while (($# > 0)); do
	case "$1" in
	--level) level="${2:?--level needs v1|v2|v3|v4}"; shift ;;
	--lang) lang="${2:?--lang needs auto|go|rust|native}"; shift ;;
	--allow) allow+=("${2:?--allow needs an ERE over the raw (mangled) function name}"); shift ;;
	-h | --help) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//; $d'; exit 2 ;;
	-*) echo "cpu-level-gate: unknown option: $1" >&2; exit 2 ;;
	*) bin="$1" ;;
	esac
	shift
done
[[ -n "${bin}" ]] || { echo "usage: cpu-level-gate.sh --level v1 [--lang auto|go|rust|native] [--allow ERE]... <binary>" >&2; exit 2; }
[[ -f "${bin}" ]] || { echo "cpu-level-gate: no such file: ${bin}" >&2; exit 2; }
[[ "${level}" == v1 ]] || { echo "cpu-level-gate: only --level v1 is implemented" >&2; exit 2; }

# Resolve auto: a Go binary carries build info `go version -m` can read.
if [[ "${lang}" == auto ]]; then
	if go version -m "${bin}" >/dev/null 2>&1 && grep -q $'\tpath\t' < <(go version -m "${bin}" 2>/dev/null); then
		lang=go
	else
		lang=rust
	fi
fi

if [[ "${lang}" == go ]]; then
	# GOAMD64 is absent when the build used the default (v1).
	goamd64="$(go version -m "${bin}" 2>/dev/null | awk '$1 == "build" && $2 ~ /^GOAMD64=/ { sub(/^GOAMD64=/, "", $2); print $2 }')"
	goamd64="${goamd64:-v1}"
	printf 'cpu-level-gate lang=go bin=%s GOAMD64=%s level=%s\n' "${bin}" "${goamd64}" "${level}"
	if [[ "${goamd64}" != "v1" ]]; then
		echo "cpu-level-gate: FAIL -- GOAMD64=${goamd64} is above ${level}" >&2
		exit 1
	fi
	echo "cpu-level-gate: PASS"
	exit 0
fi

# rust / native: disassemble and look for instructions above v1.
command -v objdump >/dev/null || { echo "cpu-level-gate: objdump not found" >&2; exit 2; }
scope=rust
[[ "${lang}" == native ]] && scope=native
if [[ "${scope}" == rust ]] && ! grep -qE '_R|_ZN' < <(objdump -t "${bin}" 2>/dev/null); then
	echo "cpu-level-gate: FAIL (usage) -- no Rust symbols in ${bin}; build unstripped" >&2
	echo "  (cargo build --release --config profile.release.strip=false)" >&2
	exit 2
fi

# Run-time-dispatched Rust kernels: compiler-generated, so the name scope keeps them, but compiled
# under #[target_feature] and called only after a CPUID check. Each entry is an ERE over the v0
# mangled name, observed on the 2026-12-17 v1 builds; add one only after reading that crate's
# dispatch code. --allow adds more (and is the only allowlist in --lang native).
if [[ "${scope}" == rust ]]; then
	allow+=(
		'3aes8backends11x86_vaes(256|512)' # aes: x86_vaes* picked by cpufeatures autodetect (azukari via oo7)
		'6memchr4arch6x86_64'              # memchr: x86_64 avx2/sse2 kernels picked by is_x86_feature_detected (kekkai)
		'4sha26sha256(3x86|7x86_sha)'      # sha2: SHA-NI backend (+SSSE3/SSE4.1) picked by cpufeatures `sha` (both)
	)
fi
allow_re=""
for a in "${allow[@]}"; do allow_re="${allow_re:+${allow_re}|}${a}"; done

# The disassembly is read whole (no grep -q, which exits 141 under pipefail -- the bug
# make-bin-release.sh records). awk classifies each instruction; see the header for the rule.
report="$(objdump -d --no-show-raw-insn "${bin}" | awk -v scope="${scope}" -v allow="${allow_re}" '
	# Deny-list of >v1 mnemonics (optional size suffix tolerated by the prefix match).
	function above_v1(m, ops) {
		if (ops ~ /%ymm|%zmm/) return 1                       # AVX2 / AVX-512 width
		if (ops ~ /\{%k[0-7]\}/) return 1                     # AVX-512 opmask
		if (m ~ /^v/ && ops ~ /%xmm/) return 1                # VEX-encoded AVX (128-bit)
		if (m ~ /^vzero/) return 1                            # vzeroupper/vzeroall (AVX)
		# Scalar v2/v3, anchored: a bare prefix let BMI2 `pext` match SSE2 `pextrw` and BMI1
		# `andn` match SSE `andnps` (both v1). tzcnt is left out on purpose: it encodes as
		# `rep bsf`, runs as bsf on pre-BMI CPUs, and LLVM emits it at baseline when the input
		# is known non-zero (found on the kekkai v1 build, 2026-12-17).
		if (m ~ /^(popcnt|lzcnt|movbe)[wlq]?$/) return 1
		if (m ~ /^crc32[bwlq]?$/) return 1
		if (m ~ /^(andn|bextr|blsi|blsmsk|blsr|bzhi|mulx|pdep|pext|rorx|sarx|shlx|shrx)[lq]?$/) return 1 # BMI1/2
		# SSE3 / SSSE3 / SSE4 (pextrw/pinsrw are SSE2 v1, so match only b/d/q here)
		if (m ~ /^(addsubp|haddp|hsubp|movddup|movshdup|movsldup|lddqu)/) return 1
		if (m ~ /^(pabs|palignr|phadd|phsub|pmaddubsw|pmulhrsw|pshufb|psign)/) return 1
		if (m ~ /^(blendp|blendvp|dpp[sd]|insertps|extractps|movntdqa|mpsadbw|packusdw|pblend)/) return 1
		if (m ~ /^(pcmpeqq|pcmpgtq|pcmpestr|pcmpistr|pextr[bdq]|pinsr[bdq]|phminposuw)/) return 1
		if (m ~ /^(pmaxs[bd]|pmaxu[dw]|pmins[bd]|pminu[dw]|pmovsx|pmovzx|pmuldq|pmulld|ptest|round[ps][sd])/) return 1
		return 0
	}
	/^[0-9a-f]+ <.*>:$/ {                                     # function header: "<addr> <name>:"
		fn = $2; sub(/:$/, "", fn)
		rust = (fn ~ /_R/ || fn ~ /_ZN/)
		allowed = (allow != "" && fn ~ allow)
		next
	}
	/^[[:space:]]+[0-9a-f]+:/ {                               # an instruction line
		if (scope == "rust" && !rust) next
		line = $0
		sub(/^[^\t]*\t/, "", line)                            # drop "  <addr>:\t"
		m = line; sub(/[[:space:]].*/, "", m)                 # mnemonic
		ops = line; sub(/^[^[:space:]]+[[:space:]]*/, "", ops); sub(/[[:space:]]*#.*/, "", ops)
		if (!above_v1(m, ops)) next
		if (allowed) { dispatched++; dfn[fn] = 1; next }
		bad++; if (bad <= 5) sample[bad] = fn " : " line
	}
	END {
		for (f in dfn) nd++
		print bad + 0, dispatched + 0, nd + 0
		for (i = 1; i <= 5 && i in sample; i++) print "  " sample[i]
	}
')"
read -r count dispatched dispatched_fns < <(printf '%s\n' "${report}" | head -1)
printf 'cpu-level-gate lang=rust scope=%s bin=%s above_v1=%s allowed_dispatch=%s in %s functions level=%s\n' \
	"${scope}" "${bin}" "${count}" "${dispatched}" "${dispatched_fns}" "${level}"
if ((count > 0)); then
	echo "cpu-level-gate: FAIL -- ${count} instruction(s) above ${level}:" >&2
	printf '%s\n' "${report}" | tail -n +2 >&2
	exit 1
fi
echo "cpu-level-gate: PASS"
exit 0
