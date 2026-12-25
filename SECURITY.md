# Security policy

azukari hands secrets from its safe to the commands you approve. A flaw in it can leak a
credential, so reports are welcome and handled privately.

## Reporting a vulnerability

Use GitHub's **private vulnerability reporting** on the repository (Security tab →
*Report a vulnerability*). Please do not open a public issue for a security report.
Include the version (`azukari --version`), a reproduction and the impact. Expect an
acknowledgement within a few days.

## Supported versions

Only the latest release is supported; fixes are not backported.

## What azukari guards

- **Files**: configuration holds a reference, `[azukari:VARIABLE:ID]`. The ID is random and says
  nothing about the value.
- **Arguments**: a reference in the command's arguments is refused, because every user can read
  `/proc/<pid>/cmdline`.
- **Logs and questions**: no value, length, prefix or argument text, ever.
- **Memory**: the process is not dumpable while it holds a value or a password: no core dump, and
  no reading by another process of the same user. It introduces itself to the agent *before* it
  holds one, since it must be readable for that.
- **Release**: a key goes only to a command the operator approved, for one session, folder and
  command. It resolves only the variables named with `--env` or `--fd`, and fails closed.
- **The rest of the safe**: the password opens only the projects in use.

## What counts as a vulnerability

A way to receive a key **without** a question that should have appeared, or to change what the
operator sees or answers:

- a request the agent attributes to the wrong process;
- an approval that covers another command, folder or session;
- a remembered approval added from outside the safe;
- a value in a log, a question or `azukari list`;
- an answer taken from somebody who was not asked: a seat (`azukari tui`, `azukari attach`) that
  answers without the password having been given, or for a session that is not its own (only
  `tui --answer-all` may), or a password shown to an attached application;
- text from a file or a command line that changes how a question looks in the terminal or in a
  window.

## What does not

No program of the same user can prevent these, so they are not azukari's to fix; a sandbox around
the untrusted program is:

- reading `/proc/<pid>/environ` (or `/proc/<pid>/fd/N`) of a server that is running;
- starting again, inside its session (in any session, for the policy `project`), a command that was
  approved;
- debugging or changing an approved program, or an application the operator attached;
- sending clicks and keys to the screen or to a terminal;
- imitating the password window, or the agent before the real one starts.

Three more are known and accepted:

- **`azukari lock` works for any program of yours.** It only takes away.
- **`azukari add` tells whether a value is already there**, by returning the reference it has. A
  program that asks must know the whole value first, and a wrong guess leaves an entry behind.
- **Names are readable while the safe is open.** `azukari list` shows names, variables, services
  and folders to any program of yours, never a value.

If in doubt, report it.

## Supply chain

`Cargo.lock` is committed and every build uses `--locked`. `make check` runs `cargo audit` and
`gitleaks`; the pre-commit hook runs gitleaks on staged changes. There is no CI yet, so those
results are the maintainer's local runs.
