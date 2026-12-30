# Changelog

All notable changes to azukari are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Changes are
recorded under `## [Unreleased]` until a version is tagged.

## [Unreleased]

## [0.5.0] — 2026-12-30

### Added

- **One question for several folders.** When an application with several projects open starts their
  servers at the same time, azukari asks once: the folders and the secrets each have a tick, and a
  secret is released where both are ticked. Before, every folder had a window of its own. An approval
  is still for one folder and command, so what you say no to in one folder is not affected by a yes
  in another. This is so in every window, in `azukari tui`, and in an application that starts
  `azukari attach --folders`; one that does not say it can, such as Zeo 0.68, gets a question for
  each folder as before.

### Changed

- Requests are gathered until none came for half a second, up to four seconds, so projects that
  start one after the other share the question. One project alone waits for one second, as before.
- A yes for many commands whose secrets are asked for *once per project* is written to the safe
  once, not once for each. The commands wait for that, so they start sooner.

### Fixed

- The password window took one line for all the folders and names it is about. With several projects
  it was as wide as the screen and cut the last ones; each folder now has a line of its own.

## [0.4.0] — 2026-12-26

azukari now stands alone: no keyring, no desktop needed, and a safe for each project.

### Before you update

- **`secret://` references stop working.** Run `azukari import --apply FILE` on each file that has
  one; it finds the value and writes the new reference. Zeo 0.67 and older still write the old form,
  so update Zeo together with this version.
- **azukari no longer reads KWallet, GNOME Keyring or any Secret Service.** Only `import` does, once,
  with `secret-tool`, for the old references it replaces.
- **Keys in a 0.3 safe are not used.** They stay in `agents.kdbx`, where KeePassXC shows them; add
  them again.
- Run `azukari lock` after the update: the old background process does not serve the new program.

### Added

- **`azukari tui`, the safe in a terminal.** It creates the safe, and lists, searches, adds, changes
  and removes secrets. While it is open, what the commands of that terminal ask for is answered there,
  without a window; with `--answer-all`, or without a graphical screen, what every command asks for.
- **A safe for each project, and one shared.** The password opens only the ones in use, not
  everything. KeePassXC opens `agents.kdbx` and with it all the others.
- **`azukari init --project DIR`** makes the safe and that project's with one password. Without it,
  the first key of a project asks for the password again.
- **What a key is for**: name, service, site, note, the last day it works (`--expires`) and the hosts
  it may be sent to (`--hosts`). A key past its day is not released, and the list says
  so.
- **`azukari list`, `edit` and `rm`.** A change is shown before it is made.
- **`azukari attach`**: an application can show the questions of the commands it starts in its own
  interface. The operator allows it with the password, which the application never sees and which
  is asked for with the first question, not before. What the project asks for while the password is
  typed, and in the half second after it, comes in the same question: an application that has to list
  the secrets first waits for that password too. What azukari says comes in English and as data, so
  the application can word it in its operator's language.
- **`--optional NAME`, a key the command can start without.** It is `--env NAME`, and when you release
  another key and not this one, the command starts without the variable. Before, one box left empty
  stopped the whole command. The question says on that row whether the command starts without it.
- **Every key that was missing is named** when a command does not start, not the first one alone.
- **An application can tell when a command it started has an old value**: the JSON of `azukari list`
  says since when each value is the one stored (`value_since_s`), `--if-open` never asks for the
  password, and `azukari status --json` says which folder to watch (`kept_in`).
- **GTK 4 windows** on GNOME, beside the Kirigami ones on Plasma.
- **The windows speak Portuguese** when the desktop does (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`,
  `LANG`), and English otherwise. `azukari tui`, the commands and the messages to other programs stay
  in English.
- **azukari understands the command line of kekkai** (and of ai-jail). The question shows first the
  program that runs inside the jail and where the jail sends the key; the jail's own options, some
  forty of them when Zeo starts it, open with a click (`o` in the terminal). A key that would go to a
  host that is not among its own is asked about every time. A line with an option azukari does not
  know is shown whole. What the jail picks anew in each run, its processors and the names of its
  logs, does not make an approval ask again.

### Changed

- **References are `[azukari:VARIABLE:ID]`**, or `[azukari:ID]` to show the code alone
  (`--code-only`). The ID is random, so renaming a key breaks nothing.
- `azukari add` takes the variable and prints the reference; it took the reference before.
- `azukari add` with a value it already has takes what was not said of it before, such as its hosts.
- A command outside the project a key belongs to is asked about every time.
- A question about keys that are asked for every time no longer offers how long to release them.
- `NPM_CONFIG_GLOBALCONFIG`, `NPM_CONFIG_PREFIX` and `OPENSSL_CONF` are no longer warned about when
  only root can write what they name. Gentoo sets the first for every program, so every window had
  the warning.
- `--headers` writes to a pipe only, as `get` does: not to a terminal, nor to a file.
- azukari introduces itself to the agent before it reads a password or a value, and not after.

### Removed

- `--allow-plain-session`, `AZUKARI_TIMEOUT` and `add --replace` (use `edit --new-value`).
- The dependencies `oo7`, `tokio` and everything they brought: 99 crates remain.

### Fixed

- A safe damaged in one particular place made azukari stop without a message. It is an error now.

## [0.3.0] — 2026-12-21

### Added

- **azukari can ask before it releases a key.** `azukari init` creates a safe, a KeePass file with a
  password of its own. From then on, everything requested together is shown in one window: who asks,
  in which folder, and the exact command that gets each key. An approval is tied to all of that and
  lasts for the session, one hour, or one use. Without a safe nothing changes.
- **`azukari add REF`** keeps a key typed in a window. `--policy` says when to ask: `session` (the
  default), `project`, `each` or `each+password`.
- **`azukari open`, `lock` and `status`** open the safe, close it and revoke every approval, and list
  what is approved.
- A package without an exact version (`npx -y some-mcp`) is marked in the window and starts unticked.

### Changed

- With a safe, `import` writes to it instead of the keyring, and a key found in both comes from the
  safe. What the safe lacks still comes from the keyring, unasked.
- Programs named `init`, `open`, `lock`, `status`, `add` or `agent` now run as `azukari -- open`.

## [0.2.0] — 2026-12-21

### Added

- **`azukari import FILE` moves the keys a file holds in plain text to the keyring.** It reads JSON
  with `mcpServers` (`.mcp.json`, `~/.claude.json`) and `NAME=value` files. Without `--apply` it only
  shows what it would do. With it, each key is stored and read back before the file changes, and
  only the places that held a key are rewritten. `--env NAME` chooses the variables.
- **`azukari get REF` hands one value to another program through a pipe.** It refuses a terminal and
  a file.

### Changed

- A program named `get` or `import` now runs as `azukari -- import`, as one named `check` does.

### Fixed

- The README and the help said that a longer `AZUKARI_TIMEOUT` makes azukari work with KeePassXC's
  confirmation of each access. By KeePassXC's source code it does not: the item stays `locked`.

## [0.1.3] — 2026-12-20

### Changed

- The linux-amd64 binary now runs on every 64-bit x86 CPU (x86-64-v1); 0.1.2 needed x86-64-v3.
  Nothing else changed.

## [0.1.2] — 2026-12-20

### Fixed

- The linux-amd64 binary runs on any x86-64-v3 CPU (Haswell, Zen 1 and newer). The 0.1.1 one died
  with an illegal instruction on a CPU without AVX-512: it carried a Rust standard library built for
  the build machine. `scripts/build-release.sh` now compiles with the official toolchain and refuses
  a binary that does not start on an emulated Haswell. A build from source was never affected.

### Security

- `serde_json` is past RUSTSEC-2026-0649, -0650 and -0659, and the yanked `serde` 1.0.229 and
  `pin-project-lite` 0.2.18 are gone. azukari's own code is unchanged.

## [0.1.1] — 2026-12-02

### Changed

- **Licensed under Apache-2.0 only** (was `MIT OR Apache-2.0`): `LICENSE-APACHE` became
  `LICENSE` and `LICENSE-MIT` was removed, matching the rest of the Zeo workspace. No code
  changed; the binary behaves exactly as 0.1.0.

## [0.1.0] — 2026-11-22

The first tagged version: stages 0–3 of the design (exec mode, `--headers`, `check --json`,
`--fd`) and stage 2's integration tests against a real `oo7-daemon`. Not on crates.io.

### Added

- **Exec mode**: `azukari --env NAME... [--] COMMAND [ARG]...` replaces each variable
  named with `--env`, whose value must be `secret://SERVICE/ACCOUNT`, with the one Secret
  Service item whose attributes are `service=SERVICE account=ACCOUNT` — what
  `secret-tool store` writes — searched across every collection, then execs the command
  (same PID, stdio untouched).
- **Only named variables are resolved.** A reference in any other variable is passed
  through untouched and its name logged once at `warn`, so a reference inherited from the
  MCP client's environment never becomes a secret in every wrapped server.
- Fails closed with exit 2, naming the variable, never a value: a named variable unset,
  not a reference, malformed, present twice in the environment, unresolved, locked,
  matched by two or more items (`ambiguous`), or resolving to an empty value
  (`empty_or_locked`, what KWallet returns for an item of a locked wallet).
- A reference anywhere in the command's arguments is refused with exit 2.
- The Secret Service session is encrypted (DH); `--allow-plain-session` accepts a provider
  that refuses it, logged at `warn`; without it such a provider fails with
  `encryption_refused`.
- The process is not dumpable while it holds values (`PR_SET_DUMPABLE=0`); the exec'd
  command gets its normal dumpability back.
- `AZUKARI_TIMEOUT` (seconds, default 5) bounds every lookup and every D-Bus call.
- `AZUKARI_LOG` (`off`, `error`, `warn`, `info`, `debug`; default `error`): one JSON object
  per line on stderr, before the exec only. References appear as
  `secret://SERVICE/<sha256:…>`; argument text never appears.
- `--headers NAME=VALUE...` prints the JSON object Claude Code's `headersHelper` expects;
  references may appear anywhere inside a value; CR/LF and other control characters are
  refused.
- `check [--json] [--env NAME]... [FILE...]` reports whether each reference resolves
  without ever reading a value (search and lock state only); a dead or hung store is asked
  once.
- `--fd NAME` delivers NAME's value — any bytes, NUL included — as a sealed memfd at
  offset 0 and sets NAME to `/proc/self/fd/N`.
- A locked collection that hides its items from a search (oo7-daemon's, whose attributes
  are encrypted) is reported as `locked`, not `not_found`: while any collection is locked,
  a reference found nowhere is `locked`, so the advice is to unlock rather than to store a
  second copy.
- Integration tests against the real `oo7-daemon` on a private bus with a throwaway
  keyring (`tests/oo7_daemon_service.rs`): resolve over DH with the value never in clear
  on the bus; absent from argv, stderr and azukari's files; missing, locked, duplicate and
  empty items exit 2 before the command runs; `check --json` never calls `GetSecret`.
  Skipped loudly where `oo7-daemon` is not installed.
- Exit codes: 2 usage or resolution error, 126 not executable or exec failed (with the
  reason, e.g. `too_big` for E2BIG), 127 command not found, otherwise the command's own
  status.
