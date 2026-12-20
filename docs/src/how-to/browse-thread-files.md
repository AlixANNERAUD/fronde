# Browse a thread's files

Each conversation has a working folder, where its agent writes. You can open any file in it from
the chat.

## Open the files

- Select the folder button, **Fichiers**, in the conversation header. A panel opens on its
  **Fichiers** tab, with a tree of the working folder. On a wide screen the panel sits on the right
  of the conversation. On a phone or a narrow window it slides in from the right.
- Or select a path in a message of the agent. A Markdown link to a file of the working folder, and
  inline code that is exactly the path of a file, open that file. The path can be relative to the
  working folder or absolute. Any other path stays text.

On a wide screen, drag the left edge of the panel or click the handle to enter a width in pixels.
From the selected tab, press Shift+Tab to focus the handle. Use Left and Right to move it,
Home for the narrowest panel, End for the widest, or Enter to type a width. Select **OK** to
apply that width or press Escape to cancel. The browser remembers your choice. If you shrink the
window, the panel leaves room for the conversation and returns to your chosen width when it fits again.
The panel stays open when you change conversations and shows the new conversation's folder.

When the panel opens, the selected tab gets focus. Loading a previously open file does not move
focus away from the tab or a message you are writing. Use Left and Right to move through the tabs,
or Home and End to move to the first or last one. Press Enter or Space to open the focused tab.
On a wide screen, choose **Fichiers** in the header to return to the file tab from another tab.
Keyboard focus follows. **Modifications** and a sub-agent’s **+** in the conversation overview
also focus the requested tab, even if it is already selected.
Press Escape from the panel, or select **Fermer le panneau**, to close it and return to what opened
it. On a narrow screen, close the panel to use the rest of the page.

When you use **Retour à la liste** from the keyboard, focus moves to the working folder heading.
Folders come first, then files by name. Each file shows its size and the time it changed. Nothing
watches the folder: select **Actualiser** to read it again.

The button shows in developer mode and in [simple mode](use-simple-mode.md).

## Keep several files open

In developer mode, select **+** beside a file in the list to open it in a separate panel tab.
If you opened a file from a chat message or selected its name in the list, select **+** in
the **Fichiers** preview header instead. Selecting **+** again returns to the existing tab.
You can keep three file tabs open. Close one before opening a fourth.

Each tab keeps its own preview, source search and reading position. **Actualiser** in a
file tab reads that file again. To close one file, select the cross next to its path or
press Delete while its tab has focus. Closing the panel, leaving the conversation or
losing the connection discards these temporary tabs. After a disconnect, **Fichiers**
also forgets the file you were reading. Wait for the conversation and its listing
to sync, then open the folder and choose a file again. A path in the chat becomes
clickable only after the node confirms that file again.

## What you see

| File | Shows as |
| --- | --- |
| Markdown (`.md`, `.markdown`) | The rendered text. **Source** shows the file as it is. |
| CSV and TSV | A table, when each row has the same 2 to 50 columns, for the first 500 rows. Else its source. **Source** shows the file as it is. |
| PNG, JPEG, GIF, WebP | The image. |
| Other UTF-8 text, HTML and SVG included | The source, with line numbers and the colours of its language. Ctrl+F searches it. |
| Anything else | A download link. |

The type comes from the bytes of the file, not from its name. A file of more than 10 MiB is a
download only. The viewer is read only. The download button in the header gives any file as it is.

Preview errors and download links follow your [interface language](use-the-settings-page.md#interface-language).
Changing the language does not translate the file name or its contents.

A rendered Markdown file loads images only from the working folder. An image with a web address
shows as a link, as in the chat. It draws [math](../reference/math.md), as the chat does.

## Check a task’s pull request

In developer mode, open the conversation of a [Git task](work-on-a-git-project.md).
The project owner must have provided the GitHub repository as `--github owner/repo` when adding
the project. Fronde uses that binding and the task branch, not a remote URL from the checkout.

1. Select **Fichiers**, then **Pull requests**. Check the repository and branch. Opening the tab
   reads the task from the node only.
2. For a public repository, select **Consulter GitHub**. For a private repository, use
   **Ouvrir sur GitHub** instead. That link opens GitHub’s own search in your browser, where you
   can sign in. The panel does not use a GitHub account or accept a token.
3. For one open pull request, the panel reads its checks and reviews. For several, select
   **Détails de la PR** on the one you want. **Actualiser sur GitHub** repeats the lookup.

Switching tabs cancels unfinished requests. When you return, Fronde checks the task with
the node again. If it is the same task, you see the last completed list and any finished
review details without another GitHub request. Select **Actualiser sur GitHub** to get
new results. Closing the panel, changing conversations or losing the connection clears
these results.

The public lookup sends the repository and branch from your browser to `api.github.com` without
cookies or credentials. It looks for open pull requests whose source and target are in the same
repository. A local branch that has not been pushed has no pull request on GitHub. The panel
never publishes a branch, creates a pull request, posts a review or merges code.

Checks and commit statuses refer to the pull request’s head commit, not local changes. The review
history marks reviews on a different commit. It is not a decision about whether you can merge.
**Références** links up to ten distinct `#123` mentions in the title and description to the same
repository. A mention need not be a linked or closing issue.

The viewer reads one page per request (up to 100 entries) and refuses GitHub responses over 4 MiB.
Unexpected states show as unknown. For a partial list, an unavailable check or a public API rate
limit, open the pull request on GitHub.

If you already use the [GitHub CLI](https://cli.github.com/manual/gh_pr), you can also check
from your own terminal. Replace the repository and branch with those in the panel. Check the
source repository and target branch before using the pull request number. Fronde does not run
these commands or read your CLI credentials.

```sh
gh pr list --repo github.com/acme/widget --head fronde/17-83f1521a --state open
gh pr checks 42 --repo github.com/acme/widget
```

## Review changes by turn

In developer mode, select **Fichiers**, then **Modifications**. In a Git project conversation,
select a turn from the list. The number is the event that started the turn. Open a file to see
its old and new line numbers. Select **+** beside a line to put its path, side, turn and text in
the message box as a quote. Add your comment and check the message before you send it. This
does not edit the file or send anything on its own.

If you switch conversations or reconnect in the same session, **Modifications** stays selected. Fronde
hides the old comparison and waits for the current conversation to finish syncing before
loading its changes. A reconnect to the same history reopens the turn you chose if it is still
listed. Otherwise Fronde shows the latest turn. You can close the panel or choose another tab
while you wait. If the list cannot be read or a comparison does not match the selected turn,
Fronde shows an error instead of an empty comparison. Select **Actualiser** to try again.

A draft with a diff quote cannot go out until the connected conversation confirms its log.
A reconnect to the same history keeps your draft. If the log changes or becomes shorter,
Fronde removes quotes from the old history but keeps your text and attachments. Check the
new diff and quote it again if needed.

The comparison starts just before the prompt reaches the agent and ends when the prompt returns.
An earlier edit is the starting point, not a change. Anyone writing at the same time may also
have changed the files. A separate team review or retry is not part of this comparison. With no
registered project there is no turn history.

The list keeps the latest 20 recorded turns. It covers small text files under `checkout`, including
new source files, not Git metadata, file modes, or changes made and undone in the same turn.
**Vue incomplète** means a snapshot or a file could not be shown safely and in full. A missing
comparison is not evidence that no file changed. See the [limits and
protections](../explanation/security.md#review-of-a-project-checkout).

## Limits

- The viewer does not open a symbolic link that leads outside the working folder, a file with more
  than one name (a hard link), or a special file such as a pipe. They show as **lien** or
  **fichier spécial**. A symbolic link that stays inside the folder opens.
- Some tools make hard links, such as a local `git clone`. The viewer does not open these files.
- A listing holds at most 5000 entries.
- A sub-agent has its own folder. Open its conversation to browse it. A team review or retry uses
  the folder of the original task.

See [Files of a working folder](../explanation/security.md#files-of-a-working-folder) for the
protections.
