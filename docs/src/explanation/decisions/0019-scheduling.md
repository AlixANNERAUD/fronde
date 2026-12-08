# 0019. Scheduling

Status: Accepted (2026-12-08)

## Context

A person asks for recurring work, such as a budget each month. The node must start this work
with no person in front of it. A run can need an answer that the person gives hours later. A run
also spends the quota of a subscription.

## Decision

A schedule is a row in `fronde.db`: a title, a task, a rule, a provider, an account and the next
due time. The owner approves each new schedule and each removal on a card.

### Rules and time zone

A rule is a cron expression with five fields. The node evaluates it in `[data] timezone`. On a
clock change, a fixed time in a gap runs when the clock moves forward. A fixed time in a repeated
hour runs on its first occurrence. A change of the time zone applies when the node calculates the
next due time.

### Runs

Each run is a new thread. The task is its first message. After downtime, each overdue schedule
runs once.

The node *skips* an occurrence when:

- the previous run of the schedule is still active: a turn runs or waits for an agent slot, or a
  card is open, in the thread of the run or in a sub-agent of it;
- the provider or the account of the schedule is not configured;
- `[threads] max_running` is 1, so no slot is available for background work.

The node *pauses* a schedule when the subscription reserve is reached. It sets the next due time
to the reset of the usage window. If the reset is unknown, it tries again one hour later.

The main conversation shows each skip and each pause.

### Card waits

A card of a run, or of a sub-agent of the run, ignores its usual timeout. It stays open for
`[schedules] wait_timeout` and one more hour. At `wait_timeout`, the scheduler closes the card.
If the turn that asked still runs, the scheduler stops the run and its sub-agents. A notice in
the thread of the run names the missing answer.

Each turn of a run, and of its sub-agents, runs at most `[threads] child_turn_timeout` plus
`[schedules] wait_timeout`. The first part is the time to work. The second part is the time to
wait for one card.

The approval card of a schedule change closes when its tool call ends. The agent therefore gives
the shell command a timeout of 10 minutes.

### Agent slots

A run takes a background slot ([ADR 0013](0013-kept-agent-slot.md)). Your message in the thread
of a run takes the slot that the pool keeps for you.

### Notifications

The node sends no push notification. Push is not built. A card shows in the web chat only.

## Consequences

Good: one scheduler and the existing threads, cards and reserve run recurring work. A person can
answer hours later.

Bad:

- The person sees a waiting card only when they open the chat.
- A run that waits for a permission holds an agent slot. With `max_running = 3`, two such runs
  hold both background slots, and sub-agents wait.
- A stop of the node between the creation of the thread and its first message loses that run.
- A restart of the node expires a permission card, as for any thread. The run then does not name
  the missing answer.
- A reserve with an unknown reset time adds one notice each hour.
- If several cards of one run wait, the notice names only the oldest one. The stop of the run
  closes the others.
- A run that the reserve stops while it waits for a slot keeps its empty thread, and
  `schedules_list` shows it as the last run.
