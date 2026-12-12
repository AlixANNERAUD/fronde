# Scheduling

A schedule stores a task and the rule that determines when to run it. The owner approves
the task, account policy and three upcoming times in one chat card. A task can be a
short instruction or a request to use a skill from the node's skills directory.

The node uses the configured [time zone](../reference/configuration.md#data) to evaluate
the five fields of a cron rule. The approval card describes simple rules in French and
shows complex rules as cron text. The next three dates show their UTC offsets so the
owner can check the local times. On a clock change, a fixed time in a gap runs when the
clock moves forward. A fixed time in a repeated hour runs on its first occurrence.

Each run starts a root thread with a title that begins with *Planning*. The task is its
first message. If the schedule names an account, the run uses that account. Otherwise it
uses the provider's current default account. The run shares the pool of background slots
with sub-agents. Your message in the thread of a run takes the slot that the pool keeps
for you. The daily sub-agent counts still apply to sub-agents started by a
scheduled run.

A scheduled run is a turn that the owner does not start. Thus, scheduled runs never use
[Antigravity](decisions/0020-antigravity-provider.md). The node refuses a proposal for the
provider `agy`. This includes a proposal with no provider on a node whose provider is `agy`.
The node skips each occurrence of a stored `agy` schedule and shows the reason in the main
conversation.

The node skips an occurrence when the previous run of the schedule is still active: a
turn runs or waits for an agent slot, or a card is open, in the thread of the run or in
one of its sub-agents. It also skips when the provider or the account is not configured,
or when the pool has only the owner's slot. When the
[subscription reserve](subscriptions.md) is reached, the node pauses the schedule: it is
due again when the usage window resets, or one hour later if the reset time is unknown.
The same applies when a run reaches the reserve while it waits for an agent slot. The
main conversation, or the thread of that waiting run, shows the reason.

The owner's pause in [settings](../how-to/use-the-settings-page.md#scheduled-tasks)
disables the schedule until the owner resumes it. It does not stop a run that already
started. Resuming calculates the next occurrence after the time of the request in the node's
time zone. It does not change the approved task or account policy.

After downtime, each enabled overdue schedule runs once if the account and a background slot
permit it. The scheduler advances to the first occurrence after the current time. The
database saves the next due time and creates the thread in one transaction. If the node
stops during a run, the thread follows the same interruption rules as other threads.
A change to the node's time zone takes effect when the next due time is calculated. The
stored due time remains in effect until then.

The owner answers ordinary request cards in the thread of the run, or in the thread of
one of its sub-agents. The [pending request tray](../how-to/use-threads.md#find-the-cards-waiting-for-you)
lists both even when the owner has folded the sub-agents. These cards ignore their usual timeout:
they stay open for the
[wait limit](../reference/configuration.md#schedules) and one more hour. If a card remains
open at the wait limit, the scheduler closes it. If the turn that asked still runs, the
scheduler stops the run and its sub-agents. A notice in the thread of the run names the
missing answer. The node sends no push notification.

Each turn in the thread of a run, your replies included, and each turn of its sub-agents,
runs at most `[threads] child_turn_timeout` plus the wait limit.

See [Set up a recurring task](../how-to/set-up-a-recurring-task.md). The choices and
their limits are in [ADR 0019](decisions/0019-scheduling.md).

## Proposal: a private reminder for one event

**Not available yet.** Today the [calendar tools](../reference/tools.md#reminders)
write tasks (`VTODO`) to a calendar. This proposal would instead use the node's
scheduler to put a reminder in the owner's private Assistant thread. No model turn,
calendar write, search of other threads or work on Central is needed.

The owner would pick one timed, non-repeating event and confirm how many minutes
before it to be reminded. Show the node, calendar, event and both times with their
offsets in the node's configured time zone. Subtract the minutes in UTC: in Paris on
29 March 2026, 45 minutes before 03:30 (+02:00) is 01:45 (+01:00).

Keep one watch per **owner, node, connection, collection, UID and occurrence**.
The occurrence is always `single` here. Neither the start nor the ETag identifies
the event. Before delivery, check that exact event again:

- If it moved, recalculate the due time. Deliver from that time until just before
  the start, even after downtime. Never deliver after the event starts.
- A confirmed cancellation or deletion ends the watch. Absence from a list proves
  neither: [unreadable events can be omitted](../how-to/configure-calendar.md#what-to-expect).
  Distinguish an ambiguous match from an unavailable read. In either case, wait for
  a fresh, unambiguous result instead of using the old time.
- Pause, cancellation and revoked access invalidate outstanding checks. Resume
  requires a fresh check. Never switch nodes or accounts to find a match.

In one transaction, verify permission and the watch revision and save a single
receipt under that key. The receipt is the private reminder, identifying the event
and its start. Retries, restarts and later edits must not add another. A generic
device notification is optional and comes after commit. Its success or failure
neither marks the reminder read nor changes delivery. Only the owner can acknowledge it.

Run the offline examples with Python 3.10+ and system time zone data:
`python3 docs/contracts/test_assistant_reminder.py`. They model the decisions only.
Fronde still needs an exact calendar read that preserves cancellation and recurrence
information, durable storage, and integration with the scheduler and chat.
