# azukari

*azukari* (預かり, "held in custody") keeps your API keys in KeePass files and hands each one
to the command that needs it, after asking you.

Keys for MCP servers and other tools usually sit in plain text in configuration files, where
an agent, a backup or a commit can carry them away. With azukari the file holds a
**reference** instead:

```text
[azukari:FIGMA_API_KEY:k7m2q9x4]      the variable, for people, and the code that decides
[azukari:k7m2q9x4]                    the same secret, showing the code alone
```

The code is random, not made from the key, so whoever reads it learns nothing.

azukari needs no keyring, no desktop and no other program: a terminal is enough. KeePassXC
opens the same files.

## Start

```sh
azukari tui
```

It creates the safe, and lists, adds, changes and removes secrets. To move the keys you
already have in a file:

```sh
azukari import ~/.claude.json            # shows what it would do, changes nothing
azukari import --apply ~/.claude.json    # does it
```

To set one up by hand, `azukari add FIGMA_API_KEY` asks for the key and prints its reference.
Put it in the environment, and azukari in front of the command, **naming** the variable:

```json
"figma": {
  "command": "azukari",
  "args": ["--env", "FIGMA_API_KEY", "--", "npx", "-y", "figma-developer-mcp@0.13.3", "--stdio"],
  "env": { "FIGMA_API_KEY": "[azukari:FIGMA_API_KEY:k7m2q9x4]" }
}
```

When the server starts, azukari asks you, puts the key in that variable, and **becomes** the
command: same process, nothing left in between. If anything named does not resolve, it exits 2
and the command does not start.

If the command can do without a key, name it with `--optional` instead of `--env`: when you release
another key and not this one, the command starts without that variable. Released nothing, nothing
starts, and a key that is missing or expired always stops it.

Only variables named with `--env` or `--optional` are resolved. A client hands its whole environment to every
server; resolving all of it would give each server every key.

## What you are asked

Everything requested together is **one question**: who asks, in which folder, and for each key
the exact command that would get it. You tick what to release and for how long. For a
[kekkai](https://github.com/zeo-workspace/kekkai) jail it says first which program runs inside and
where the jail sends the key; the jail's own options open with a click.

| `--policy` | azukari asks |
|---|---|
| `session` (default) | once per session, folder and command; for up to 8 hours |
| `project` | once per folder and command, then remembered; for keys of little value |
| `each` | every time |
| `each+password` | every time, with the safe's password |

- **An approval is tied to** the key, the session (the application or terminal that asks), the
  folder, the program's file and its interpreter, the command line, and the variables that can
  lead it to other code (`PATH`, `NODE_OPTIONS`, `npm_config_*`…). Change one and azukari asks
  again.
- **It asks every time**, whatever the policy, when the command runs outside the project the key
  belongs to, or when a kekkai jail would send the key to a host that is not among its `--hosts`.
- **A package without an exact version** (`npx -y some-mcp`) starts unticked: approving it would
  also approve whatever is published tomorrow.
- **A question you did not expect is the alarm.** Deny it, and look at what asked.
- **A late answer counts**: the server may have given up by then (Claude Code waits 30 seconds,
  Zeo 60), so reconnect it. A "no" holds for 30 seconds, so a server that retries does not ask
  again at once.

### Where you are asked

1. **In the terminal**, while `azukari tui` is open: what the commands of that same terminal ask
   for. With `--answer-all`, or on a machine without a graphical screen, what every command asks
   for.
2. **In an application** that shows the questions itself, for the commands it starts; see
   [For applications](#for-applications).
3. **In a window** otherwise: Kirigami on Plasma (`qml6`, Kirigami, layer-shell-qt), GTK 4 on
   GNOME (`gjs`), and a `pinentry` with a window for the password. On other desktops, whichever is
   installed.

## The safe

Each project has a safe of its own, and one more is shared by all of them:

```text
~/.local/share/azukari/
  agents.kdbx          opened by your password; holds only the keys of the others
  compartments/*.kdbx  one per project, the shared one, and the list of what exists, without values
```

**The password opens only what is in use**: the project the command runs in, the shared safe,
and the ones a request names. The rest stays encrypted, even in memory. An open one closes after
8 hours, when the screen locks, when the machine sleeps, or with `azukari lock`, which also
revokes every approval.

- **KeePassXC**: open `agents.kdbx` and it opens the others too, each in a tab. Change what you
  like; azukari sees it the next time it opens the safe.
- **Which project**: the git repository the folder is in, or the folder itself. `--project DIR`
  and `--shared` choose another.
- **Copy the whole folder** to back it up. Without it or its password the keys are gone; nobody
  can recover them.
- The first secret of a new project asks for the password again: the new safe's key has to go
  under it. `azukari init --project DIR` makes the first project's safe with the password you choose.

## Commands

```text
azukari [--env NAME]... [--optional NAME]... [--fd NAME]... [--] COMMAND [ARG]...
azukari --headers NAME=VALUE...
azukari get REF
azukari check [--json] [--env NAME]... [FILE]...
azukari tui [--answer-all]
azukari init [--project DIR]
azukari open | lock | status [--json]
azukari list [--all] [--json] [--if-open]
azukari add [PLACE] [FIELD]... [--stdin] [--json] [--code-only] VARIABLE
azukari edit [PLACE] [FIELD]... [--new-value] REF
azukari rm REF
azukari import [--apply] [PLACE] [--env NAME]... [--code-only] FILE
azukari attach
```

`azukari --help` explains each. What it does not say:

- **`--fd NAME`** is for a server that reads a key file: the value goes into a sealed memory file
  and NAME becomes its path (`sh -c 'server --key-file "$NAME"'`).
- **`--headers`** prints what Claude Code's `headersHelper` expects:
  `"headersHelper": "azukari --headers 'Authorization=Bearer [azukari:GH_TOKEN:g1thvb00]'"`. It
  writes to a pipe only, as `get` does.
- **`get`** writes to a pipe only, `GH_TOKEN=$(azukari get '[azukari:g1thvb00]') gh …`. It refuses
  a terminal, where the key would stay on screen, and a file. Prefer `--env`: with `get` the shell
  holds the key too.
- **`check`** never opens the safe and never asks. While it is closed, the answer is `safe_closed`.
- **`edit`, `rm`** show what will change and wait for a yes.
- **Fields** help you recognise a key later (`--name`, `--service`, `--site`, `--note`) or limit it:
  `--expires 2027-01-31` stops azukari from releasing it once that day is over, in UTC, and the list
  says so; `--hosts A,B` says where it may be sent.
- In a shell, YAML and TOML, a reference needs quotes: brackets mean something there.
- A program named like one of azukari's words runs as `azukari -- open`.

`AZUKARI_LOG` is `off`, `error` (default), `warn`, `info` or `debug`: JSON lines on stderr. The
background process writes what it did, never a value, to `~/.local/state/azukari/agent.log`.

Exit codes: **2** usage or resolution error, **126** command not executable or exec failed,
**127** command not found, otherwise the command's own status.

## Moving keys out of a file

`azukari import FILE` reads JSON with `mcpServers` (a project's `.mcp.json`, Claude Code's
`~/.claude.json`), `NAME=value` lines (a `.env`), and the `secret://` references of azukari 0.3 in
any text file.

- Which variables are keys is a guess from their name and value; the run without `--apply` shows
  them. `--env NAME` (repeatable) moves exactly the ones you name.
- With `--apply` each key is stored **and read back** before the file changes, and only those places
  change. If anything fails the file stays as it was, and a second run takes up from there.
- **No copy of the old file is kept**, because it would hold the keys. Copies that already exist
  (backups, git history) still do: replace those keys at their service.
- **Close Claude Code before importing `~/.claude.json`**: it saves that file while it runs.
- A program that reads a `.env` by itself now sees the reference: start it with
  `azukari --env NAME -- program`.
- Keys in HTTP headers and in arguments are listed, not moved.

**Coming from 0.3**: its references no longer work, and azukari no longer reads a keyring. Run
`import` on each file that has one. For that step only, it reads the old value from the keyring
with `secret-tool`, and removes nothing from there.

## For applications

An application can show azukari's questions in its own interface. It starts `azukari attach`
itself, as a direct child, before it starts anything that needs a secret, and keeps it running.
When there is a first question, azukari asks the operator, in a window of its own, for the safe's
password, and says what it allows; without it, the questions stay in azukari's windows and
`attach` ends. What is said, in JSON lines:

```text
stdout  {"attached":true}
stdout  {"ask":{"n":1,"seconds":120,"question":{"release":{"program":"zeo","folder":"/work","items":[…]}}}}
stdin   {"answer":{"n":1,"answer":{"release":{"items":[0],"lasts":"session"}}}}
stdout  {"over":{"n":2}}
stdout  {"dismissed":true}
```

- `items` in the answer are positions; none of them is a no. `lasts` is `once`, `session` or `hour`.
- With `azukari attach --folders`, what several folders ask for at the same time is one question.
  It then has `folders` too: each with its `folder` and, in `items`, the positions of what is asked
  for in it. Give each a tick, and answer with `folders`, the positions of the ticked ones, beside
  `items`: a secret is released where both are ticked. Without `folders` in the answer it is a no.
  A question about one folder has only `folder`, as above, and without the option every question is.
- A question may also be `{"change":{"title":…,"lines":[…],"action":…}}`, answered with
  `{"change":true}`.
- What azukari says is in English. For your own words, a `release` item says with `shared` that its
  safe is the one for every project, and each of its `warnings` has, besides `text`, a `why`:
  `other_folder` (`place`), `other_hosts` (`hosts`, `own`), `no_version` (`package`) or `other_code`
  (`variables`). A removal has `removes` (`name`, `about`, `reference`, `place`, `shared`). Show the
  `text` of a `why` you do not know. Any other change has `edits` (`name`, and `fields` with `field`,
  `old` and `new`; an empty text is nothing).
- `command` is the whole command line. For a jail there is `jailed` too: `runs`, the program inside;
  `jail`, the file of the jail; `hosts`, where it sends the value, which the program then never has
  (empty: the program has it); and `options`. Show `runs` first, and never only the end of a line you
  split yourself: `kekkai --exec /bin/x -- claude` runs `/bin/x`.
- `over` means that nobody waits for that answer any more, and `dismissed` that the operator did
  not give the password: do not attach again by yourself. Any other end is the agent's own
  (`azukari lock`, an upgrade).
- The application gets the questions of **its own session** only, and never the password: that is
  always asked in azukari's window. When it closes, windows are used again.

A command keeps the value it started with. To say when that is an old one, compare `value_since_s` in
`azukari list --all --json --if-open` (when the value was stored; a new name or note does not count)
with what it was at the start. `--if-open` never asks for the password: a closed safe is the reason
`safe_closed` and exit code 2. Ask again when something changes in the folder that
`azukari status --json` calls `kept_in`.

## Security model

**Protects** a key at rest in configuration files, in arguments (a reference there is refused,
because every user can read them), in logs, and from a program that quietly asks for it: that one
gets a question on your screen. azukari takes who is asking from the kernel, never from the
request, and serves only itself. Before a password or a key is in its memory, it makes itself
unreadable to your other programs. Questions carry names, never a value.

**Does not stop code that already runs as you and is after the keys.** It can read the environment
of a server that is running, start again a command you approved, change its files, move your mouse,
or imitate the password window. A sandbox stops that, with azukari outside and the untrusted
program inside. An approved server can also misuse its key: give keys the least permission they
need, and use `--hosts` with a kekkai jail, where the program never sees the real value.

An application you attached answers for the commands it starts: attach only one you would trust
with those keys.

No network. azukari writes only its own folder, the log and the file you give to `import --apply`.

## Dependencies

| Crate | Why the standard library is not enough |
|---|---|
| `keepass` | reads and writes the safe. Its writer is young, so every save is read back and compared before it replaces the file |
| `rust-argon2`, `chrono` | a constant and a date type that `keepass` asks for; both already in its tree |
| `zeroize` | wiping values after use |
| `rustix` | sealed memory files, hiding the process, the sender of each message, the raw terminal; without `unsafe` |
| `sha2` | noticing that a file or a command changed |
| `serde`, `serde_json` | the messages, `--json`, the logs, and the files `import` reads |

Arguments, the terminal interface and D-Bus's three signals (read from `dbus-monitor`) are done by
hand: what holds passwords is better small.

## Development

```sh
make check        # fmt, clippy (with and without test-support), tests, release build,
                  # cargo audit, gitleaks
```

The tests never touch your safe, keyring or screen: each has a home of its own, an empty
environment and a scripted operator. `azukari-memstore`, built only with the `test-support`
feature, is the same program with that operator in place of the windows. `tests/interface.rs` runs
`azukari tui` in a real terminal, which needs `python3`.

`scripts/build-release.sh` makes the release archive, for x86-64-v1, in a Debian 12 container.

## License

Apache-2.0 — see [`LICENSE`](LICENSE).
