# 0022. Skill and memory proposals

Status: Accepted (2026-12-08)

## Context

A task can produce a reusable procedure or a lasting fact. If Fronde saves it without review,
outside content can change the instructions that later threads load. Direct memory entries for
facts the owner states or confirms need little friction.

## Decision

Use the existing request card to review each proposal. Show the changed lines with the file path.
Require a live call to apply the answer. Cancel or expire the request if the call, turn or node
ends before the owner can answer. Check the file against the reviewed version before applying
the change.

Use the current memory store for proposed additions, replacements and removals. Keep direct
memory writes for facts the owner stated or confirmed and edits that add no new facts.

Store shared skills in a Git repository under `<data>/skills`. Each proposal changes one
`SKILL.md`. Commit that file after approval. If the commit fails, restore the previous file
state. Use the existing home preparation step to install the approved files.

## Consequences

The owner can review the full change and use Git to undo a skill commit. Existing skill
directories stay usable. The first approval imports existing files when the repository has no
commits. A rejected or expired proposal stays in the card history. An open proposal cannot be
answered after a node restart. Long changes must fit the card or be split into smaller proposals.
