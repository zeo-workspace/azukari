# azukari

*azukari* (預かり, "held in custody"): the keyring holds the secret, and azukari only hands
it to a command at the moment it starts.

API keys for MCP servers and other tools usually sit in plain text in configuration files
(`settings.json`, `.mcp.json`, `~/.claude.json`) or, worse, in a command line, where every
user on the machine can read them through `/proc/<pid>/cmdline`. azukari lets the file keep
a **reference** instead, and resolves it from the Secret Service (KWallet, GNOME Keyring,
KeePassXC, oo7-daemon) when the command starts.

## Usage

If the keys are already in a file, let azukari move them:

```sh
azukari import ~/.claude.json            # shows what it would do, changes nothing
azukari import --apply ~/.claude.json    # does it
```

To set one up by hand, store the value once, with the standard tool:

```sh
printf %s 'the-key' | secret-tool store --label 'Figma API key' service figma account api-key
```

Put the reference in the environment, and azukari in front of the command, **naming**
the variable it must resolve:

```json
"figma": {
  "command": "azukari",
  "args": ["--env", "FIGMA_API_KEY", "--", "npx", "-y", "figma-developer-mcp", "--stdio"],
  "env": { "FIGMA_API_KEY": "secret://figma/api-key" }
}
```

At start azukari replaces each variable named with `--env` by the one item stored with
`service=SERVICE account=ACCOUNT`, then **execs** the command: same PID, same stdio,
nothing left in between. If any named reference does not resolve — item missing, wallet
locked, two items matching, an empty value, no session bus, timeout — it exits 2 before
the command starts, naming the variable.

**Only named variables are resolved.** An MCP client hands its whole environment to every
server it starts; resolving everything would turn one `GITHUB_TOKEN=secret://…` exported in
a shell profile into a token inside every wrapped server. A reference in a variable that
was not named is passed through untouched (the server sees the literal text, as it would
without azukari), and azukari logs the variable's name once at `warn`.

```text
azukari [--allow-plain-session] [--env NAME]... [--fd NAME]... [--] COMMAND [ARG]...
azukari [--allow-plain-session] --headers NAME=VALUE...
azukari check [--json] [--allow-plain-session] [--env NAME]... [FILE]...
azukari get [--allow-plain-session] REF
azukari import [--apply] [--allow-plain-session] [--env NAME]... FILE
```

- **References**: `secret://SERVICE/ACCOUNT`. The service uses `[A-Za-z0-9._-]`, the
  account the same plus `@`; anything else as `%XX`. A named variable must hold exactly
  one reference; each name may be given once.
- **Exactly one item** must carry the attributes. Two are ambiguous — a stale copy beside
  a rotated key — and fail; remove the duplicate.
- **`--fd NAME`** is for a server that reads a key file: NAME's value goes into a sealed
  memfd (binary values, NUL bytes included) and NAME becomes `/proc/self/fd/N`
  (`sh -c 'server --key-file "$NAME"'`).
- **`--headers`** prints what Claude Code's `headersHelper` expects; references may sit
  inside a value: `"headersHelper": "azukari --headers 'Authorization=Bearer secret://github/pat'"`.
- **`check`** reports each reference as `ok`, `not_found`, `locked`, `ambiguous`,
  `unavailable`, `timeout`, `encryption_refused`, `malformed`, `not_set`…, without ever
  reading a value: the FILEs' references (by line), else the `--env` names (what an exec
  would resolve), else every reference in the environment. Exit 0 only when all are `ok`.
  A reference found nowhere while a collection is locked is `locked`, not `not_found`:
  oo7-daemon's locked collection hides its items from a search, so unlock first.
  References are shown as `secret://SERVICE/<sha256:…>`, never with the account.
- **`get REF`** writes one value to a pipe, exactly as stored, for a program that takes a
  key from another command: `GH_TOKEN=$(azukari get secret://github/pat) gh …`. It refuses a
  terminal, where the key would stay on screen, and a file, where it would be plain text
  again. Prefer `--env`: with `get`, the shell holds the key too.
- **`import FILE`** moves the keys a file holds in plain text to the keyring and leaves
  references. See [below](#moving-keys-out-of-a-file).
- **`--allow-plain-session`** accepts a Secret Service that refuses the encrypted (DH)
  session. Without it such a provider fails with `encryption_refused`: a plain session
  carries the value across the bus in clear. KWallet's ksecretd, GNOME Keyring and
  `secret-tool` use the encrypted one.
- `secret-tool store` stores exactly the bytes it reads: use `printf %s`, not `echo`, or
  the newline becomes part of the key.
- A program actually named `check`, `get` or `import` runs as `azukari -- import`.

| Variable | Meaning | Default |
|---|---|---|
| `AZUKARI_TIMEOUT` | seconds allowed for each lookup and each D-Bus call (0 < t ≤ 300) | `5` |
| `AZUKARI_LOG` | `off`, `error`, `warn`, `info`, `debug` — JSON lines on stderr | `error` |

Exit codes: **2** usage or resolution error, **126** command not executable or exec failed
(the log says why: `not_executable`, `too_big`, `out_of_memory`, …), **127** command not
found, otherwise the command's own status.

## Moving keys out of a file

`azukari import FILE` reads two kinds of file:

- **JSON with `mcpServers`**: a project's `.mcp.json`, or Claude Code's `~/.claude.json`
  (its own servers and each project's). A key in a server's `env` becomes
  `secret://zeo-mcp/SERVER.VARIABLE`, the name Zeo's Secrets page uses, and the server
  starts through azukari from then on.
- **`NAME=value` lines**: a `.env`, or a program's `secrets`. The reference is
  `secret://FOLDER/NAME`. The program that reads the file now sees the reference, so start
  it with `azukari --env NAME -- program`, or have it call `azukari get`.

Which variables count as keys is a guess from their name and value; the first run, without
`--apply`, shows them. `--env NAME` (repeatable) moves exactly the variables you name instead.

With `--apply`, each key is stored **and read back** before the file changes, and only those
places change: nothing is reformatted. If anything fails, or the file was saved by another
program meanwhile, it stays as it was, and a second run picks up from there. A stored item is
never overwritten: another value under the same name sends the new one to `NAME-2`.

Know before you run it:

- **No copy of the old file is kept**, because it would hold the keys. Copies that already
  exist (backups, git history, snapshots) still do: replace those keys at their service.
- **Close Claude Code before importing `~/.claude.json`.** It saves that file while it runs
  and could put a key back. Running `import` again shows whether it did.
- **The wallet must be open when a server starts.** Inside a sandbox that keeps the session
  bus out, a server that starts through azukari does not start.
- Keys in HTTP headers and in arguments are listed, not moved: `--headers` covers the first,
  and an argument is readable by every user of the machine.

## Security model

**Protects** a secret at rest in configuration files (so in commits, backups, screenshots,
and an agent reading the file), in argv (a reference in the command's arguments is refused
rather than substituted), and in logs (never a value, its length, a prefix, the account,
or the text of an argument). The value reaches the child only through its environment or a
sealed memfd, and only for the variables the configuration names. It is read over an
encrypted Secret Service session. While azukari holds it, the process is not dumpable: no
core dump can write it to disk, and no same-uid process can read its memory; `execve`
gives the server its normal dumpability back. azukari's own copies are `zeroize`d.

**Does not protect** against a process running as the same user: it can ask an unlocked
Secret Service for the item directly, or read `/proc/<pid>/environ` of the server. That
limit is the store's, not the launcher's; a sandbox that keeps the session bus out closes it.
**KeePassXC's confirmation of each access does not work with azukari yet**: by its source
code, KeePassXC shows an item nobody approved as locked and asks only when a client requests
the unlock, which azukari never does, so the launch fails with `locked`. azukari never unlocks or
prompts: a locked item is an error, and so is an empty value (KWallet returns one for an
item of a locked wallet), so a launch never waits on a dialog nobody sees and never starts
with an empty key.

A value is never written to disk, and never put in argv. No network, no config file of its own.
The only file azukari ever writes is the one given to `import --apply`.

## Dependencies

| Crate | Why the standard library is not enough |
|---|---|
| `oo7` | the Secret Service client (D-Bus, the encrypted session); the crate Zed uses, packaged in bentoo as `app-crypt/oo7` |
| `tokio` | oo7's async runtime, current-thread only; `time` for the timeout, `sync` for connecting lazily |
| `zeroize` | wiping values after use |
| `rustix` | `memfd_create` and file seals for `--fd`, `PR_SET_DUMPABLE`, the kind of file stdout is (`get`), without `unsafe` |
| `sha2` | the short account hash in logs and `check` (already in oo7's graph) |
| `serde`, `serde_json` | the JSON of `--headers`, `check --json` and the logs; the files `import` reads |

Arguments are parsed by hand: six modes and four options do not need a parser crate.
Dev-only: `zbus` (the fake Secret Service in `tests/fake`) and oo7's `unstable` feature
(its DH key exchange and AES, so the fake can speak the encrypted session); neither adds
a crate, and the release build does not see the feature.

## Development

```sh
make check        # fmt, clippy -D warnings (with and without test-support), tests,
                  # release build, cargo audit, gitleaks
```

`scripts/build-release.sh` makes the release archive, for x86-64-v1, in a Debian 12 container.

The tests never touch a real session bus or wallet: every command they start gets an
empty environment and a bus address of their own. `azukari-memstore` (built only with the
`test-support` feature) is the real launcher wired to a fixed in-memory store, for the
exec and leak tests; `tests/fake` runs a fake Secret Service on a private `dbus-daemon`
with no service directories, for the oo7 path: the encrypted and the plain session,
locked, ambiguous, empty and unsearchable cases.

`tests/oo7_daemon_service.rs` proves the same path against the real `oo7-daemon`: each
test starts a private `dbus-daemon` and the daemon with its `HOME` and `XDG_*` in a
temporary directory, so its keyring is a throwaway one, seeds items through oo7's client
API, and records the bus with `dbus-monitor --pcap` to show the session is DH and the
value never crosses in clear. It runs on the lab image, which has `oo7-daemon`; where the
daemon is not on `PATH` each test prints `SKIPPED … NOT covered` and passes, and
`AZUKARI_REQUIRE_OO7_DAEMON=1` turns that into a failure.

## License

Apache-2.0 — see [`LICENSE`](LICENSE).
