# Review proposals

Ask Fronde to propose a reusable procedure as a skill or a fact from a task as a memory entry.
You can also submit a proposal from a shell that is connected to the hub.

```sh
fronde skill propose ./monthly-review
fronde memory propose memory "Review the account at the end of each month."
```

The skill directory must contain only `SKILL.md`. To keep another file, put its content in
`SKILL.md`, or add the file by hand to the shared skills repository and commit it. Git must be
on the node's `PATH` to apply a skill proposal.

1. Open the proposal card in the chat. It appears in the calling thread, or in the main thread
   for an outside client.
2. Read the file path and changed lines. A minus sign marks a removed line. A plus sign marks
   an added line.
3. Select **Approuver** to apply the change, or **Refuser** to discard it. If the chat reports that the change failed, check the file and ask for a new proposal.

The card stays open for seven days. You can answer after the turn ends or the node restarts.
Memory additions append to the current file if there is space. Skill changes and memory
replacements require the reviewed file to match the current file. A thread loads the latest
approved files when its agent starts.

To undo a skill change, find and revert its commit from the node's shell. Run `git log` in
`<data>/skills`, then run `git revert <commit>` in the same directory.
