# Review proposals

Ask Fronde to propose a reusable procedure as a skill or a fact from a task as a memory entry.
You can also submit a proposal from a shell that is connected to the hub.

```sh
fronde propose skill ./monthly-review
fronde propose memory memory "Review the account at the end of each month."
```

The skill command reads `monthly-review/SKILL.md`. Git must be on the node's `PATH` for the
node to apply a skill proposal.

1. Open the proposal card in the chat. It appears in the calling thread, or in the main thread
   for an outside client.
2. Read the file path and changed lines. A minus sign marks a removed line. A plus sign marks
   an added line.
3. Select **Approuver** to apply the change, or **Refuser** to discard it. If the file changed
   during review, ask for a new proposal.

The card expires after 10 minutes. A thread loads the latest approved files when its agent starts.

To undo a skill change, find and revert its commit from the node's shell. Run `git log` in
`<data>/skills`, then run `git revert <commit>` in the same directory.
