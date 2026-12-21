# Security policy

azukari hands secrets from the Secret Service, or from its own safe, to a command's
environment. A flaw in it
can leak a credential, so reports are welcome and handled privately.

## Reporting a vulnerability

Use GitHub's **private vulnerability reporting** on the repository (Security tab →
*Report a vulnerability*). Please do not open a public issue for a security report.
Include the version (`azukari --version`), a reproduction and the impact. Expect an
acknowledgement within a few days.

## Supported versions

Only the latest release is supported; fixes are not backported.

## What azukari guards, and what it does not

It guards secrets **at rest in configuration files** (they hold `secret://SERVICE/ACCOUNT`
instead of the value), **in argv** (a reference in the command's arguments is refused,
because `/proc/<pid>/cmdline` is readable by every user), **in logs** (no value, length,
prefix, account or argument text is ever logged), **on the bus** (an encrypted session is
required unless `--allow-plain-session` is given), and **in core dumps** (the process is
not dumpable while it holds values). It resolves only the variables a configuration names
with `--env`/`--fd`, never ones inherited from the client. It fails closed: an unresolved,
locked, ambiguous or empty reference exits 2 before the command starts.

It does **not** guard against a process running as the same user. Such a process can ask
an unlocked Secret Service for the item itself, or read the server's
`/proc/<pid>/environ` (or `/proc/<pid>/fd/N` for `--fd`). That limit belongs to the store;
a sandbox that keeps the session bus out is what closes it. `get` hands the value to whoever
runs it, through a pipe only, and `import` rewrites a file you name: both act with your
rights and give no process anything it could not already ask the keyring for. The README's "Security model" section has the details.

With a safe (`azukari init`), a key is released only after the operator approves it, for one
session, folder and command. A way to receive a key **without** a window that should have
appeared is a vulnerability: a request the agent attributes to the wrong process, an approval
that covers another command, a remembered rule added from outside the safe, a value in a log or
in the approval window, an answer that did not come from the window. These are not, because no
program of the same user can prevent them: reading `/proc/<pid>/environ` of a server that runs;
starting again, inside its session (in any session, for the policy `project`), a command that was
approved; debugging or changing an approved program; sending clicks and keys to the screen; and
imitating the password window or the agent before the real one starts. Any program of yours may also run `azukari lock`:
it only takes away. If in doubt, report it.

## Supply chain

`Cargo.lock` is committed and every build uses `--locked`. `make check` runs
`cargo audit` and `gitleaks`; the pre-commit hook runs gitleaks on staged changes.
There is no CI yet, so those results are the maintainer's local runs.
