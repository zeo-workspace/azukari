# Changelog

All notable changes to azukari are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Changes are
recorded under `## [Unreleased]` as they land; that section is renamed
`## [X.Y.Z] — YYYY-MM-DD` when the tag `vX.Y.Z` is cut.

## [Unreleased]

### Added

- **Exec mode**: `azukari [--] COMMAND [ARG]...` replaces every environment value of the
  form `secret://SERVICE/ACCOUNT` (or `keyring://…`) with the Secret Service item whose
  attributes are `service=SERVICE account=ACCOUNT` — what `secret-tool store` writes —
  searched across every collection, then execs the command (same PID, stdio untouched).
- Fails closed: an unresolved, locked, malformed or embedded reference exits 2 before the
  command starts and names the variable and reference, never a value.
- A reference anywhere in the command's arguments is refused with exit 2.
- `AZUKARI_TIMEOUT` (seconds, default 5) bounds every lookup and every D-Bus call.
- `AZUKARI_LOG` (`off`, `error`, `warn`, `info`, `debug`; default `error`): one JSON object
  per line on stderr, before the exec only.
- `--headers NAME=VALUE...` prints the JSON object Claude Code's `headersHelper` expects;
  references may appear anywhere inside a value; CR/LF and other control characters are
  refused.
- `check [--json] [FILE...]` reports whether each reference resolves, without values: the
  environment's by default, or the references found in the given files, by line.
- `--fd NAME` delivers NAME's value as a sealed memfd and sets NAME to `/proc/self/fd/N`.
- Exit codes: 2 usage or resolution error, 126 not executable, 127 command not found,
  otherwise the command's own status.
