# azukari

*azukari* (預かり, "held in custody"): the keyring holds the secret, and azukari only hands
it to a command at the moment it starts.

API keys for MCP servers and other tools usually sit in plain text in configuration files
(`settings.json`, `.mcp.json`, `~/.claude.json`) or, worse, in a command line, where every
user on the machine can read them through `/proc/<pid>/cmdline`. azukari lets the file keep
a **reference** instead, and resolves it from the Secret Service (KWallet, GNOME Keyring,
KeePassXC, oo7-daemon) when the command starts.

It can also keep the keys in a safe of its own and **ask before it releases one**: see
[Asking first](#asking-first).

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
azukari init | open | lock | status [--json]
azukari add [--policy POLICY] [--replace | --stdin] REF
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
- **`import FILE`** moves the keys a file holds in plain text to the safe, or to the
  keyring if there is no safe, and leaves references. See [below](#moving-keys-out-of-a-file).
- **`--allow-plain-session`** accepts a Secret Service that refuses the encrypted (DH)
  session. Without it such a provider fails with `encryption_refused`: a plain session
  carries the value across the bus in clear. KWallet's ksecretd, GNOME Keyring and
  `secret-tool` use the encrypted one.
- `secret-tool store` stores exactly the bytes it reads: use `printf %s`, not `echo`, or
  the newline becomes part of the key.
- A program named like one of azukari's own words (`check`, `get`, `import`, `init`, `open`,
  `lock`, `status`, `add`, `agent`) runs as `azukari -- open`.

| Variable | Meaning | Default |
|---|---|---|
| `AZUKARI_TIMEOUT` | seconds allowed for each lookup and each D-Bus call (0 < t ≤ 300); waiting for the operator's answer does not count | `5` |
| `AZUKARI_LOG` | `off`, `error`, `warn`, `info`, `debug` — JSON lines on stderr | `error` |

Exit codes: **2** usage or resolution error, **126** command not executable or exec failed
(the log says why: `not_executable`, `too_big`, `out_of_memory`, …), **127** command not
found, otherwise the command's own status.

## Asking first

A keyring that is open gives any program of yours any key, without a word. With a safe of
its own, azukari asks first, in **one window for everything requested together**:

```sh
azukari init                                  # choose the safe's password
azukari add secret://figma/api-key            # type the key in a window
azukari add --policy each secret://github/pat # ask every single time for this one
```

The configuration files stay as they are. When a server starts, a background process
(`azukari agent`, started by itself) opens the safe with your password and shows who asks:
the application, the folder, and for each key the exact command that would receive it.
You tick what to release and for how long. A server left unticked does not start; its log
says `denied`.

| Policy | azukari asks |
|---|---|
| `session` (default) | once per session, folder and command; the approval lasts up to 8 hours |
| `project` | once per folder and command, then never again while the safe is open; for keys of little value |
| `each` | every time |
| `each+password` | every time, and for the safe's password too |

- **An approval is tied to** the key, the session (the application or the terminal that
  asks), the folder, the program's file and the interpreter that runs it, its command line,
  and the variables that can lead it to other code (`PATH`, `HOME`, `NODE_OPTIONS`,
  `npm_config_*`…). Change one and azukari asks again.
- **`project` holds in every session**, so any program of yours can start that same command
  again and read the key from it. `azukari get` and `--headers` cannot use it: they give the
  value to whoever started azukari, so there it means `session`.
- **A package without an exact version** (`npx -y some-mcp`) starts unticked: approving it
  would also approve whatever is published tomorrow. Write `some-mcp@1.4.2`.
- **A window you did not expect is the alarm.** Deny it, and look at what asked.
- **`azukari status`** lists what is approved now; **`azukari lock`** closes the safe and
  revokes it all. Locking the screen or suspending closes the safe but keeps the approvals
  given for a time; the safe also closes after 8 hours.
- **The safe is a KeePass file** (`~/.local/share/azukari/agents.kdbx`), which KeePassXC and
  other programs open: group = service, title = account, and the field `azukari.policy`.
  Back it up yourself: without the file or its password, the keys are gone.
- **The keyring still works.** A key the safe does not have comes from the keyring, unasked,
  so remove from the keyring what you moved. `import` and `add` write to the safe.
- **If you answer late**, the server may have given up (Claude Code waits 30 seconds, Zeo 60).
  The approval counts: reconnect the server and it starts without another window.
- **Without a screen azukari refuses**: it never asks on the terminal and never waits. A
  "no" also holds for 30 seconds, so a server that retries does not reopen the window.

The windows need Qt's `qml6` with Kirigami and layer-shell-qt (KDE Plasma has them), and a
`pinentry` with a window. They read none of your folders, so no file there can change what
they show or answer; that is also why they do not follow your colours. The agent writes what it did, never a value, to
`~/.local/state/azukari/agent.log`. To stop using the safe, move its file away.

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
- **The wallet or the safe must be open when a server starts**, or somebody must be there to
  open the safe. Inside a sandbox that keeps the session bus and the agent's socket out, a
  server that starts through azukari does not start.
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

**With a safe**, a program that quietly asks for a key gets a window on your screen instead
of the key. The agent believes nothing the request says: it takes the process from the kernel,
serves only the azukari program itself, and reads the command and folder from `/proc`. The
approval window is given names, never a value, and remembered approvals are kept inside the
safe, where another program cannot add one.

**A safe does not stop code that already runs as you and is after the keys.** It can read the
environment of a server that is running, start again a command you approved, change its files,
act inside a session you approved, move your mouse, or imitate the password window or the
agent itself. It cannot be stopped from azukari's
side; a sandbox can (azukari outside, the untrusted program inside). An approved server can
also misuse its key: give keys the least permission they need.

A value is never written in plain text to disk, and never put in argv. No network, no
configuration file. azukari writes only the file given to `import --apply`, the safe
(encrypted), and the agent's log and socket.

## Dependencies

| Crate | Why the standard library is not enough |
|---|---|
| `oo7` | the Secret Service client (D-Bus, the encrypted session); the crate Zed uses, packaged in bentoo as `app-crypt/oo7` |
| `tokio` | oo7's async runtime, current-thread only; `time` for the timeout, `sync` for connecting lazily |
| `zeroize` | wiping values after use |
| `rustix` | `memfd_create` and file seals for `--fd`, `PR_SET_DUMPABLE`, the kind of file stdout is (`get`), the sender of each message to the agent (`SCM_CREDENTIALS`), without `unsafe` |
| `keepass` | reads and writes the safe; nothing else in Rust writes the format. Its writer is young, so every save is read back and compared before it replaces the file |
| `rust-argon2` | only the version constant `keepass` asks for; already in its graph |
| `sha2` | the short account hash in logs and `check` (already in oo7's graph) |
| `serde`, `serde_json` | the JSON of `--headers`, `check --json` and the logs; the files `import` reads |

Arguments are parsed by hand: a dozen modes with few options each do not need a parser crate.
Dev-only: `zbus` (the fake Secret Service in `tests/fake`) and oo7's `unstable` feature
(its DH key exchange and AES, so the fake can speak the encrypted session); neither adds
a crate, and the release build does not see the feature.

## Development

```sh
make check        # fmt, clippy -D warnings (with and without test-support), tests,
                  # release build, cargo audit, gitleaks
```

`scripts/build-release.sh` makes the release archive, for x86-64-v1, in a Debian 12 container.

The tests never touch a real session bus, wallet, safe or screen: every command they start gets an
empty environment and a bus address of their own. `azukari-memstore` (built only with the
`test-support` feature) is the real launcher wired to a fixed in-memory store, for the
exec and leak tests, and `tests/agent.rs` runs the real agent with scripted answers in place
of the windows; `tests/fake` runs a fake Secret Service on a private `dbus-daemon`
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
