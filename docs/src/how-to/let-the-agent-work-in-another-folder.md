# Let the agent work in another folder

An agent reads and writes only its own folders (see
[Where the agent runs](../explanation/security.md#where-the-agent-runs)). To work in another
folder, it asks Fronde to run a program there. Fronde confines that program to the folder. The
agent itself gains no access.

You need the agent's sandbox: Linux, with `[agent] sandbox = true`, the default. Without the
sandbox, the agent already reaches every file that your user reaches, and Fronde does not offer
this. You also need Linux 6.12 or later (Landlock ABI 6). On an older kernel, Fronde refuses
every command.

## Ask for it

Name the folder in your message, for example "run the tests of `~/code/blog`". The agent also
asks on its own when a command fails with `Permission denied`. It runs:

```sh
fronde exec --in ~/code/blog -- git log --oneline -5
fronde exec --in ~/code/blog --write -- sh -c 'sed -i s/teh/the/g README.md'
```

Without `--write`, the program can only read the folder. See
[`fronde exec`](../reference/command-line.md#fronde-exec).

## Answer the card

The card names the conversation, the access (*lecture seule* or *lecture et écriture*), the
folder, and the whole command. When the folder's path has characters outside ASCII, the card
also shows it with their code points, so that a look-alike letter of another script shows.

| Button | Effect |
| --- | --- |
| *Cette fois* | Fronde runs this command. The next one asks again. |
| *Pour cette conversation* | Fronde runs any command in this folder, with this access, for this conversation. A restart of Fronde forgets it. |
| *Toujours pour ce dossier* | Fronde runs any command in this folder, with this access, for every conversation. Fronde keeps the approval in its database. |
| *Refuser* | Nothing runs. |

Read the buttons with care. *Pour cette conversation* and *Toujours pour ce dossier* approve the
folder, not the program on the card.

- An approval to read does not approve writing.
- An approval names one folder. A parent folder or a subfolder gets its own card.
- A card that nobody answers closes after 10 minutes.

Fronde runs no command that holds a secret that it keeps, and shows no card for it. The program
must read such a secret from a file.

## What the program gets

The program reads the folder, and writes it with `--write`. It also reads and writes the
conversation's working folder, so that the agent can use the results. The
[security page](../explanation/security.md#a-command-in-an-approved-folder) lists every grant.

`HOME` and `TMPDIR` name an empty temporary directory, made for this command and removed after
it. A tool finds none of your configuration there, and its caches do not last: `npm` or `cargo`
download their packages again for each command. `[agent] read` does not apply to the program, so
a tool installed in your home, by a version manager for instance, works only if the `PATH`
entries alone hold all of it.

## Folders that Fronde refuses

Fronde shows no card for these folders:

- your home directory, `/`, and every folder that holds your home. Fronde takes as your home
  both `$HOME` and the home of your account in the password database, which differ under a
  service manager or `sudo`. When the database does not give your account, as in some containers,
  or when neither home is a folder below `/`, it refuses every folder;
- the conversation's working folder and every folder inside it, which the agent reaches already;
- a folder that is, holds or is inside the data directory, the configuration's directory, a
  secret file, systemd's credentials, `/dev`, `/proc` or `/sys`;
- a hidden folder of your home (a name that starts with `.`), and every folder inside one, such
  as `~/.ssh`, `~/.claude`, `~/.config/gh` or `~/code/blog/.github`. Programs keep tokens and
  credentials in hidden folders;
- a folder that is, holds or is inside the target of a symbolic link, when the link is a hidden
  entry of your home, or is directly in `~/.config`, `~/.local`, `~/.local/share` or
  `~/.local/state`. With `~/.zshrc` linked to `~/dotfiles/zshrc`, Fronde refuses `~/dotfiles`.
  Fronde does not follow links that are deeper;
- a folder that is, holds or is inside a folder that one of these variables names:
  `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `CARGO_HOME`, `GNUPGHOME`, `CODEX_HOME`,
  `CLAUDE_CONFIG_DIR`, `DOCKER_CONFIG` or `GH_CONFIG_DIR`;
- a folder that holds a file that `KUBECONFIG`, `AWS_CONFIG_FILE` or
  `AWS_SHARED_CREDENTIALS_FILE` names, and the folder of that file with every folder inside it.
  Fronde reads these variables from its environment and from `[agent] env`, and ignores a relative
  path. A value that is your home, or holds it, adds no rule: `GNUPGHOME=$HOME` refuses no project;
- with `--write`, a folder that is, holds or is inside a place programs run from: a system
  directory, an entry of the `PATH`, the adapter's install or the `fronde` program.

A symbolic link counts as the folder that it points to. Fronde does not detect a hard link: a
hard link to a credential file inside an approved folder is readable, because Landlock checks the
path that a program uses to open a file.

Keep the configuration file in a directory of its own: Fronde refuses every folder inside the
configuration's directory.

## When the agent cannot ask

Only a turn that your message started can ask. A run of a
[recurring task](set-up-a-recurring-task.md) counts as yours. Fronde refuses a turn that a
sub-agent's result started, a background review, and every sub-agent.

## Remove a permanent approval

Fronde has no command for this yet. Stop Fronde, then delete the row with SQLite:

```sh
sqlite3 <data>/fronde.db "DELETE FROM exec_approvals WHERE folder = '/home/you/code/blog'"
```

## Limits

- The program gets no terminal and no standard input.
- It has no token and cannot connect to Fronde: it cannot call Fronde's tools.
- It stops after 10 minutes, or after `--timeout` (at most one hour). It also stops when the turn
  ends or when you press *Stop*.
- Fronde returns the first 8 KiB and the last 24 KiB of each output stream.
- Without a systemd user manager (in a container, for example), a process that the program starts
  in a new session can outlive it. That process stays confined.
