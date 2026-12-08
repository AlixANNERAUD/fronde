# 0024. Team policy for delegated tasks

Status: Accepted (2026-12-08)

## Context

A parent thread can delegate work. It does not have the usage readings for all subscription accounts.
A task that changes files can benefit from a review by another model.

## Decision

Let the parent give the task kind. Use a ladder in the configuration to select a provider, model and
account. Try each step in order. Within a step, prefer the account with the most measured headroom
above the reserve. Use active turn counts to break ties. Use the daily limits when headroom is
unknown.

For an implementation or mechanical task, check its workspace for changes. If a change occurs,
request a review from a different model. Retry failed tasks on a later step. Two review rejections
also cause a retry by default.

Run each review and retry in a separate child thread. Use the original workspace and a separate
home and session. Count each child against the kept and daily limits. Keep one running place for
the task while it waits for its follow-up. Release the original process before the follow-up
starts. Limit the follow-up to one turn so it releases the workspace when it returns its result.
The original turn delivers the final result through the existing wait or wake.

## Consequences

The parent gets the result and the verdict together. Each review and retry has its own log.
The same limits and reserved agent slot apply to follow-ups. A restart can interrupt a task with
work still in its workspace. Fronde does not restart review or retry steps after a restart.

The first version uses file changes in the task workspace. Review of service writes requires
the service write journal.
