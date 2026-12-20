#!/usr/bin/env bash
#
# Builds the release's linux-amd64 archive for x86-64-v1, every 64-bit x86 CPU,
# and refuses a binary that does not start on an emulated first-generation one.
#
# It compiles in a Debian 12 container with the official Rust toolchain, never
# with the host's. A distribution may build Rust's standard library for its own
# CPU, and that library is copied into every binary whatever target-cpu says:
# 0.1.1 went out like that, and died with SIGILL on CPUs without AVX-512.
#
# The image is the one Zeo's portable build makes
# (zeo-patches/release/portable/Containerfile; scripts/release-portable.sh there
# builds it). AZUKARI_BUILD_IMAGE names another with a Rust from rustup.
#
# Usage: ./scripts/build-release.sh [output directory, default target/dist]

set -euo pipefail

readonly LEVEL="x86-64"
readonly CPU="Opteron_G1"
readonly IMAGE="${AZUKARI_BUILD_IMAGE:-zeo-portable:62873e507961}"

die() {
	printf 'build-release: %s\n' "$*" >&2
	exit 1
}

for tool in docker qemu-x86_64 tar sha256sum; do
	command -v -- "${tool}" >/dev/null || die "required tool not found on PATH: ${tool}"
done
docker image inspect "${IMAGE}" >/dev/null 2>&1 || die "no such image: ${IMAGE}"

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "${root}/Cargo.toml" | head -n 1)"
[[ -n "${version}" ]] || die "no version in Cargo.toml"
mkdir -p -- "${1-${root}/target/dist}" "${root}/target/portable"
out="$(cd -- "${1-${root}/target/dist}" && pwd -P)"
name="azukari-${version}-linux-amd64"
[[ ! -e "${out}/${name}" ]] || die "${out}/${name} already exists"
scratch="$(mktemp -d)"
trap 'rm -rf -- "${scratch}"' EXIT

# The source is read-only; the crates are fetched once, into target/portable.
docker run --rm --user "$(id -u):$(id -g)" \
	--volume "${root}:/src:ro" --volume "${root}/target/portable:/build" --workdir /src \
	--env CARGO_HOME=/build/cargo-home --env CARGO_TARGET_DIR=/build/target \
	--env RUSTC_WRAPPER= --env RUSTFLAGS="-C target-cpu=${LEVEL}" \
	"${IMAGE}" cargo build --locked --release --bin azukari
binary="${root}/target/portable/target/release/azukari"

# The libraries come from the same image: the host's may need the host's CPU.
container="$(docker create "${IMAGE}" true)"
for library in ld-linux-x86-64.so.2 libc.so.6 libgcc_s.so.1; do
	docker cp --follow-link "${container}:/lib/x86_64-linux-gnu/${library}" "${scratch}/" >/dev/null
done
docker rm "${container}" >/dev/null
printed="$(qemu-x86_64 -cpu "${CPU}" "${scratch}/ld-linux-x86-64.so.2" \
	--library-path "${scratch}" "${binary}" --version)" ||
	die "the binary does not start on an emulated ${CPU}"
[[ "${printed}" == *"${version}"* ]] || die "the binary prints ${printed}, not ${version}"

mkdir -- "${out}/${name}"
cp -- "${binary}" "${root}/LICENSE" "${root}/README.md" "${root}/CHANGELOG.md" "${out}/${name}/"
cd -- "${out}"
tar --sort=name --owner=root:0 --group=root:0 -czf "${name}.tar.gz" "${name}"
sha256sum "${name}.tar.gz" >"${name}.tar.gz.sha256"
printf '%s\n' "${out}/${name}.tar.gz"
