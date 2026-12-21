# Security policy

azukari hands secrets from the Secret Service to a command's environment. A flaw in it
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

## Supply chain

`Cargo.lock` is committed and every build uses `--locked`. `make check` runs
`cargo audit` and `gitleaks`; the pre-commit hook runs gitleaks on staged changes.
There is no CI yet, so those results are the maintainer's local runs.
