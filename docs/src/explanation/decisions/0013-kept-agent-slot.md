# 0013. The agent pool keeps one slot for your threads

Status: Accepted (2026-12-08)

## Context

The agent pool runs at most `[threads] max_running` agent processes. Before the node served one
person, a second semaphore kept one slot for the threads that the owner started. The removal of
the multi-user code also removed this semaphore. After the removal, sub-agents could take every
slot, and they could stop the idle agents of the threads that you use. Your next message then
waited for a sub-agent turn to end, up to `child_turn_timeout`.

## Decision

Threads that you did not start (sub-agents, and later scheduled runs) take a permit from a second
semaphore of `max_running - 1` before they take a slot. They never stop the idle agent of a thread
that you started. A thread that you started takes only a slot.

With `max_running = 1`, no slot is kept, and a sub-agent can stop your idle agent.

## Consequences

Good: a message that you send always gets an agent slot when a turn ends, and sub-agents do not
stop the agents that you use.

Bad: a sub-agent can wait until an idle agent of yours stops after `idle_stop` (10 minutes by
default). A lower `idle_stop` makes this wait shorter.
