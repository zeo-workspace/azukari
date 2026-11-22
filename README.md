# azukari

*azukari* (預かり, "held in custody"): the keyring holds the secret, and azukari only hands
it to a command at the moment it starts.

API keys for MCP servers and other tools usually sit in plain text in configuration files
(`settings.json`, `.mcp.json`, `~/.claude.json`) or, worse, in a command line, where every
user on the machine can read them through `/proc/<pid>/cmdline`. azukari lets the file keep
a **reference** instead, and resolves it from the Secret Service (KWallet, GNOME Keyring,
KeePassXC, oo7-daemon) when the command starts.

## Usage

Store the value once, with the standard tool:

```sh
printf %s 'the-key' | secret-tool store --label 'Figma API key' service figma account api-key
```

Put the reference in the environment, and azukari in front of the command:

```json
"figma": {
  "command": "azukari",
  "args": ["--", "npx", "-y", "figma-developer-mcp", "--stdio"],
  "env": { "FIGMA_API_KEY": "secret://figma/api-key" }
}
```

At start azukari replaces each `secret://SERVICE/ACCOUNT` value in its environment with the
item stored with `service=SERVICE account=ACCOUNT`, then **execs** the command: same PID,
same stdio, nothing left in between. If any reference does not resolve — item missing,
wallet locked, no session bus, timeout — it exits 2 before the command starts, naming the
reference.

```text
azukari [--fd NAME]... [--] COMMAND [ARG]...   resolve env references, then exec
azukari --headers NAME=VALUE...                print a JSON header object
azukari check [--json] [FILE]...               does each reference resolve? (no values)
```

- **References**: `secret://SERVICE/ACCOUNT`, or `keyring://…` as an alias. The service
  uses `[A-Za-z0-9._-]`, the account the same plus `@`; anything else as `%XX`. An env value
  is either a plain value or exactly one reference.
- **`--headers`** prints what Claude Code's `headersHelper` expects; references may sit
  inside a value: `"headersHelper": "azukari --headers 'Authorization=Bearer secret://github/pat'"`.
- **`--fd NAME`** is for a server that reads a key file: NAME's value goes into a sealed
  memfd and NAME becomes `/proc/self/fd/N` (`sh -c 'server --key-file "$NAME"'`).
- **`check`** lists each reference in the environment (or in FILEs, by line) with `ok`,
  `not_found`, `locked`, `unavailable`, `timeout` or `malformed`; exit 0 only when all are
  `ok`. `--json` for scripts.
- `secret-tool store` stores exactly the bytes it reads: use `printf %s`, not `echo`, or
  the newline becomes part of the key.
- A program actually named `check` runs as `azukari -- check`.

| Variable | Meaning | Default |
|---|---|---|
| `AZUKARI_TIMEOUT` | seconds allowed for each lookup and each D-Bus call (0 < t ≤ 300) | `5` |
| `AZUKARI_LOG` | `off`, `error`, `warn`, `info`, `debug` — JSON lines on stderr | `error` |

Exit codes: **2** usage or resolution error, **126** command not executable, **127**
command not found, otherwise the command's own status.

## Security model

**Protects** a secret at rest in configuration files (so in commits, backups, screenshots,
and an agent reading the file), in argv (a reference in the command's arguments is refused
rather than substituted), and in logs (never a value, its length or a prefix). The value
reaches the child only through its environment or a sealed memfd. azukari's own copies are
`zeroize`d before the exec; the copy in the new process is the delivery.

**Does not protect** against a process running as the same user: it can ask an unlocked
Secret Service for the item directly, or read `/proc/<pid>/environ` of the server. That
limit is the store's, not the launcher's — a provider that confirms each retrieval, or a
sandbox that keeps the session bus out, is what closes it. azukari never unlocks or
prompts: a locked item is an error, so a launch never waits on a dialog nobody sees.

Never logged, never written to disk, never in argv. No network, no config file of its own.

## Dependencies

| Crate | Why the standard library is not enough |
|---|---|
| `oo7` | the Secret Service client (D-Bus, the encrypted session); the crate Zed uses, packaged in bentoo as `app-crypt/oo7` |
| `tokio` | oo7's async runtime, current-thread only; `time` for the timeout, `sync` for connecting lazily |
| `zeroize` | wiping values after use |
| `rustix` | `memfd_create` and file seals for `--fd`, without `unsafe` |
| `serde`, `serde_json` | the JSON of `--headers`, `check --json` and the logs |

Arguments are parsed by hand: four modes and one option do not need a parser crate.
Dev-only: `sha2` (the leak tests compare hashes, never values) and `zbus` (the fake Secret
Service in `tests/fake`), both already in oo7's dependency graph.

## Development

```sh
make check        # fmt, clippy -D warnings (with and without test-support), tests,
                  # release build, cargo audit, gitleaks
```

The tests never touch a real session bus or wallet: every command they start gets an
empty environment and a bus address of their own. `azukari-memstore` (built only with the
`test-support` feature) is the real launcher wired to a fixed in-memory store, for the
exec and leak tests; `tests/fake` runs a fake Secret Service on a private `dbus-daemon`
with no service directories, for the oo7 path.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
