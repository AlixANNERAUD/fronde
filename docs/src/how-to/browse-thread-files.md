# Browse a thread's files

Each conversation has a working folder, where its agent writes. You can open any file in it from
the chat.

## Open the files

- Select the folder button, **Fichiers**, in the conversation header. A panel opens on its
  **Fichiers** tab, with a tree of the working folder. On a wide screen the panel sits on the right
  of the conversation. On a phone or a narrow window it takes the whole screen.
- Or select a path in a message of the agent. A Markdown link to a file of the working folder, and
  inline code that is exactly the path of a file, open that file. The path can be relative to the
  working folder or absolute. Any other path stays text.

On a wide screen, drag the left edge of the panel to change its width. You can also select that
edge and use the left and right arrow keys. The browser remembers the width. The panel stays open
when you change to another conversation, and shows that conversation's folder.

When the panel opens, the selected tab gets focus. Loading a previously open file does not move
focus away from the tab or a message you are writing. Use Left and Right to move through the tabs,
or Home and End to move to the first or last one. Press Enter or Space to open the focused tab.
Press Escape from the panel, or select **Fermer le panneau**, to close it and return to what opened
it. On a narrow screen, close the panel to use the rest of the page.

When you use **Retour à la liste** from the keyboard, focus moves to the working folder heading.
Folders come first, then files by name. Each file shows its size and the time it changed. Nothing
watches the folder: select **Actualiser** to read it again.

The button shows in developer mode and in [simple mode](use-simple-mode.md).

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

A rendered Markdown file loads images only from the working folder. An image with a web address
shows as a link, as in the chat. It draws [math](../reference/math.md), as the chat does.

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
