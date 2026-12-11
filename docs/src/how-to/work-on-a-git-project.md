# Start a task in a Git worktree

Use a fresh conversation to edit a committed version of a local project while you keep
working in the original checkout. Each task has a new branch and a separate copy of the
files. A task never takes uncommitted changes from your checkout.

You need Linux, Git, the password-protected developer chat and the
[agent sandbox](../explanation/security.md#where-the-agent-runs).
Use a repository that you own, with a normal `.git` directory. Review the project before
giving its contents to an agent, including any tracked credentials. Keep your configuration
and data outside the repository.

## Start the conversation

Stop the node. In its terminal, run:

```sh
fronde project --config fronde.toml add blog /home/me/code/blog --github alice/blog
fronde project --config fronde.toml task blog "Fix the mobile layout" --base main
fronde project --config fronde.toml tasks
```

Omit `--github` if you do not need it. Fronde does not look up the remote or contact
GitHub. The base is local: fetch any changes yourself before making the task.
[The command reference](../reference/command-line.md#fronde-project) lists the accepted bases.

Start the node again, open **Fix the mobile layout** and send a message, for example
"Fix the mobile layout in `checkout/`. Leave the changes for me to review." The task starts
no model until you send a message. The [file viewer](browse-thread-files.md) shows the
files under `checkout/`.

The agent starts one folder above the worktree. It can edit the files without access to the
original checkout or the shared Git directory. As a result, Git commands in the agent's
shell may fail. Review the changes, make commits and publish them yourself on the host.

## Finish the task

Archiving or settling the thread does not delete anything. To keep the worktree, stop here.
While any task is bound, keep the Linux sandbox and the chat password enabled. Otherwise
`fronde check` reports the problem and the node refuses to serve the chat, even on loopback.

To retire it, stop Fronde. Use `fronde project --config fronde.toml tasks`
and `git worktree list` in your original checkout to check the branch and path. Treat the task folder as untrusted:
check that its `.git` file still points to the registration in your own repository before
running Git there. Check for ignored files as well as tracked and untracked changes. Save
all work you want to keep. Once the tree is clean, remove that **linked** worktree yourself
from the original repository with `git worktree remove <path>`, without force.

Then forget the association. For thread 2:

```sh
fronde project --config fronde.toml detach 2
fronde project --config fronde.toml remove blog
```

The last command is optional. It forgets the project name only when no task refers to it.
Both commands keep your repository, branches and conversation history.

A power cut or a full disk can interrupt creation between Git and the database. If that
happens, compare the two lists above before retrying. Fronde leaves any unregistered
files and branch for you to inspect rather than trying to undo a checkout. If you restore
an older database or retry after an interruption, a new conversation skips numbers whose
working folders still exist. It neither moves nor adopts those worktrees.
