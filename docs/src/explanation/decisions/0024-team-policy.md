# 0024. Team policy for delegated tasks

Status: Accepted (2026-12-08)

## Context

A parent thread can delegate work. It does not have the usage readings for all subscription accounts.
A task that changes files can benefit from a review by another model.

## Decision

Let the parent give the task kind. Use a ladder in the configuration to select a provider, model
and account. Try each step in order. Within a step, divide measured headroom above the reserve by
the number of active turns on the account plus one. Prefer the largest share. When no reading
decides, use the daily limits.

Review changes to files in the original workspace of a successful implementation or mechanical
task. Check when the first turn ends, even if the task is waiting for its own sub-agent. Wake
turns and turns started by `threads_send` do not start a review. Select a reviewer that differs
from every author of the task. For Claude Code, treat aliases and explicit identifiers of the
same family as one model for this check.

After a rejection, give the findings to an author on the same step. When the rejection count
reaches the configured threshold on a step, continue on a later step. The default threshold is
two. After an account hits a usage limit, start routing at the same step and skip that account
for the rest of the task. Other failed attempts start routing at the next step.

Run each review and retry in a separate child thread with the original workspace and a separate
home and session. The sandbox grants a review process read access to that workspace. Keep one
running place for the task while it waits for a follow-up. Release the previous process before
the follow-up starts. Archive the follow-up after its turn and keep its log. Exclude follow-ups
from the kept limit. Count them against the daily limits when usage is unknown, because they
spend the same account quota as any other delegation.

## Consequences

The parent gets the final result with the review status first. The chat shows the result and a
short review status. The reserved agent slot also applies to follow-ups. A restart can leave
work in the workspace with its review or retry interrupted. Fronde does not resume those steps.

This scope is narrower than the first design, which also asked for a review after service writes
and after changes outside the thread directory. Confined agents cannot edit a workspace outside
their task directory. Fronde does not review delegated edits outside that workspace on
unconfined nodes. Unconfined reviewers can edit the workspace even though the prompt tells them
to leave it unchanged. Review of Service writes requires the Service write journal.

The default ladders use the identifiers that the locked Claude Code adapter exposes from its
session catalog. Family matching covers aliases, context variants and versioned identifiers.
The generic `default` entry can point to different models and does not satisfy a family choice.
The available families on live subscription accounts remain unverified.
