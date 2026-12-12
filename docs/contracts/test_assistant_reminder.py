"""Offline examples for the proposed Assistant reminder, not the Fronde scheduler."""

from dataclasses import astuple, dataclass, fields, replace
from datetime import datetime, timedelta, timezone
import unittest
from zoneinfo import ZoneInfo


@dataclass(frozen=True)
class Key:
    owner: str
    node: str
    connection: str
    collection: str
    uid: str
    occurrence: str = "single"


@dataclass(frozen=True)
class Read:
    key: Key
    revision: int  # Local watch revision captured before the read, not the remote ETag.
    kind: str
    start: datetime | None
    etag: str


@dataclass(frozen=True)
class Watch:
    key: Key
    lead: timedelta
    state: str
    revision: int = 0
    due: datetime | None = None
    receipt: tuple[Key, datetime] | None = None
    acknowledged: bool = False


def check(watch, read, now):
    """Model one conditional commit, given the watch as it stands after the read."""
    if watch.state not in ("waiting", "ambiguous", "unavailable") or watch.receipt:
        return watch
    if not all(astuple(watch.key)) or read.key != watch.key or read.revision != watch.revision:
        return watch
    current = replace(watch, revision=watch.revision + 1, due=None)
    if read.kind in ("cancelled", "deleted", "ambiguous", "unavailable"):
        return replace(current, state=read.kind)
    if read.kind != "timed-single" or read.key.occurrence != "single":
        return replace(current, state="unsupported")
    if not read.start or read.start.utcoffset() is None:
        return replace(current, state="unavailable")
    start = read.start.astimezone(timezone.utc)
    due = start - watch.lead
    if now < due:
        return replace(current, state="waiting", due=due)
    if now >= start:
        return replace(current, state="expired")
    return replace(current, state="delivered", due=due, receipt=(watch.key, start))


def feedback(watch, key, action):
    if watch.receipt and key == watch.key and action == "acknowledge":
        return replace(watch, acknowledged=True)
    return watch


PARIS = ZoneInfo("Europe/Paris")
START = datetime(2026, 3, 29, 3, 30, tzinfo=PARIS)
DUE = datetime(2026, 3, 29, 0, 45, tzinfo=timezone.utc)
KEY = Key("owner-1", "node-1", "account-1", "calendar-1", "event-1")
OPT_IN = Watch(KEY, timedelta(minutes=45), state="waiting")
EVENT = Read(KEY, 0, "timed-single", START, "version-a")


class AssistantReminder(unittest.TestCase):
    def test_elapsed_minutes_across_a_clock_change(self):
        early = check(OPT_IN, EVENT, DUE - timedelta(seconds=1))
        self.assertIsNone(early.receipt)
        self.assertEqual(early.due, DUE)
        self.assertEqual(early.due.astimezone(PARIS).isoformat(), "2026-03-29T01:45:00+01:00")
        self.assertEqual(check(OPT_IN, EVENT, DUE).receipt, (KEY, START))

    def test_move_invalidates_the_old_check_but_not_the_selection(self):
        later = replace(EVENT, start=START + timedelta(hours=2), etag="version-b")
        waiting = check(OPT_IN, later, DUE)
        self.assertEqual(waiting.due, DUE + timedelta(hours=2))
        self.assertIsNone(waiting.receipt)
        self.assertEqual(check(waiting, EVENT, DUE), waiting)
        fresh = replace(later, revision=waiting.revision)
        self.assertEqual(check(waiting, fresh, waiting.due).receipt, (KEY, later.start))

    def test_each_part_of_the_key_must_match(self):
        for part in fields(Key):
            other = replace(KEY, **{part.name: "different"})
            with self.subTest(field=part.name):
                self.assertEqual(check(OPT_IN, replace(EVENT, key=other), DUE), OPT_IN)
                missing = replace(KEY, **{part.name: ""})
                incomplete = replace(OPT_IN, key=missing)
                self.assertEqual(check(incomplete, replace(EVENT, key=missing), DUE), incomplete)

    def test_only_a_selected_timed_single_event_can_fire(self):
        for kind in ("all-day", "series", "override"):
            unsupported = check(OPT_IN, replace(EVENT, kind=kind), DUE)
            self.assertEqual(unsupported.state, "unsupported")
            self.assertIsNone(unsupported.receipt)
        occurrence = replace(KEY, occurrence="instance-1")
        series = replace(OPT_IN, key=occurrence)
        self.assertIsNone(check(series, replace(EVENT, key=occurrence), DUE).receipt)

    def test_in_flight_result_cannot_bypass_pause_or_revocation(self):
        for state in ("not-approved", "paused", "revoked", "cancelled"):
            disabled = replace(OPT_IN, state=state)
            self.assertEqual(check(disabled, EVENT, DUE), disabled)
        resumed = replace(OPT_IN, revision=2)
        self.assertEqual(check(resumed, EVENT, DUE), resumed)
        self.assertIsNotNone(check(resumed, replace(EVENT, revision=2), DUE).receipt)

    def test_confirmed_cancellation_or_deletion_is_final(self):
        for kind in ("cancelled", "deleted"):
            stopped = check(OPT_IN, replace(EVENT, kind=kind, start=None), DUE)
            self.assertEqual(stopped.state, kind)
            self.assertIsNone(stopped.receipt)
            retry = replace(EVENT, revision=stopped.revision)
            self.assertEqual(check(stopped, retry, DUE), stopped)

    def test_an_inconclusive_read_can_recover_before_the_start(self):
        for kind in ("ambiguous", "unavailable"):
            blocked = check(OPT_IN, replace(EVENT, kind=kind, start=None), DUE)
            self.assertEqual(blocked.state, kind)
            self.assertIsNone(blocked.receipt)
            retry = replace(EVENT, revision=blocked.revision)
            late = check(blocked, retry, DUE + timedelta(minutes=5))
            self.assertEqual(late.receipt, (KEY, START))
            self.assertIsNone(check(blocked, retry, START).receipt)

    def test_missing_time_or_offset_cannot_fall_back_to_the_old_due_time(self):
        waiting = check(OPT_IN, EVENT, DUE - timedelta(minutes=1))
        for start in (None, START.replace(tzinfo=None)):
            read = replace(EVENT, revision=waiting.revision, start=start)
            blocked = check(waiting, read, DUE)
            self.assertEqual(blocked.state, "unavailable")
            self.assertIsNone(blocked.due)
            self.assertIsNone(blocked.receipt)

    def test_a_failed_notice_is_neither_a_retry_nor_an_acknowledgement(self):
        delivered = check(OPT_IN, EVENT, DUE)
        self.assertEqual(delivered.receipt, (KEY, START))
        self.assertEqual(feedback(delivered, KEY, "notice-sent"), delivered)
        failed = feedback(delivered, KEY, "notice-failed")
        self.assertEqual(failed, delivered)
        self.assertFalse(failed.acknowledged)
        self.assertEqual(check(failed, EVENT, DUE), failed)
        moved = replace(
            EVENT, revision=failed.revision, etag="version-c", start=START + timedelta(hours=1)
        )
        self.assertEqual(check(failed, moved, DUE + timedelta(hours=1)), failed)
        self.assertEqual(feedback(failed, replace(KEY, owner="other"), "acknowledge"), failed)
        seen = feedback(failed, KEY, "acknowledge")
        self.assertTrue(seen.acknowledged)
        self.assertEqual(seen.receipt, delivered.receipt)
        self.assertEqual(feedback(seen, KEY, "acknowledge"), seen)


if __name__ == "__main__":
    unittest.main()
