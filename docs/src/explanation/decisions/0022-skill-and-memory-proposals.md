# 0022. Skill and memory proposals

Status: Accepted (2026-12-08)

## Context

A task can produce a reusable procedure or a lasting fact. If Fronde saves it without review,
outside content can change the instructions that later threads load. Direct memory entries for
facts the owner states or confirms need little friction.

## Decision

Use a form card with the file path and the complete difference. Save the planned change with
the request. The owner can approve it for seven days, after the calling turn ends or the node
restarts. The request service applies the approved change even if the caller stopped waiting.
It shows a notice if the change fails.

Use the current memory store for additions, replacements and removals. Check the current size
and append when applying an addition. Check that the file still matches the reviewed version
when applying a replacement or removal. Keep direct memory writes for facts the owner stated or
confirmed and edits that add no new facts.

Store shared skills in a Git repository under `<data>/skills`. Each proposal changes one
`SKILL.md`. Commit that file after approval. If the commit fails, restore the previous file
state. Use the existing home preparation step to install the approved files.

After a successful delegated task or a successful turn with more than eight tool calls, send
one background prompt in the same session. Use the account reserve to decide whether it can run.
The prompt asks for proposals only when the work produced a reusable procedure or a lasting fact.
Skip the prompt when the session is unavailable or may still hold a lasting permission. Give
the owner's late answers priority. Set `[threads] proposal_review_tool_calls` to change the
threshold or to zero to turn off both triggers.

## Consequences

The owner can review the full change and use Git to undo a skill commit. Existing skill
directories stay usable. The first approval imports existing files when the repository has no
commits. Commit hand edits before proposing a change to the same skill. A declined or expired
proposal stays in the card history. The difference must fit in the form body's 32 KiB limit
and the card's 64 KiB limit. If the node stops between recording approval and applying the
change, check the file and submit a new proposal if necessary.

Fronde ships no starter skills. The owner's procedures depend on the tools and services they
have installed. The owner can add a procedure once it has been tested with their setup.
