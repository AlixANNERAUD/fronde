"""Offline examples only. No routine execution, accounts or service calls."""

from dataclasses import dataclass, field, replace
import unittest
from uuid import uuid4


def require_labels(*values):
    if not all(type(value) is str and value.strip() for value in values):
        raise ValueError("Incomplete identity")


@dataclass(frozen=True, order=True)
class Change:
    target: str
    minor_units: int
    currency: str
    evidence_revision: str

    def __post_init__(self):
        require_labels(self.target, self.currency, self.evidence_revision)
        if type(self.minor_units) is not int:
            raise ValueError("Use integer minor units")


@dataclass(frozen=True)
class Plan:
    owner: str
    node: str
    revision: str
    scope: str
    override: str
    changes: tuple[Change, ...]
    evaluated_at: int = field(default=0, compare=False)

    def __post_init__(self):
        require_labels(self.owner, self.node, self.revision, self.scope, self.override)
        if type(self.evaluated_at) is not int:
            raise ValueError("Invalid evaluation time")
        if type(self.changes) not in (tuple, list) or any(
            type(change) is not Change for change in self.changes
        ):
            raise ValueError("Unsupported change")
        # Only independent changes have presentation order. Keep duplicates.
        object.__setattr__(self, "changes", tuple(sorted(self.changes)))


class Runs:
    """One routine, one writer. Each claim models a single locked decision."""

    def __init__(self):
        self._plans = {}
        self._states = {}
        self._latest = None

    def simulate(self, plan):
        if type(plan) is not Plan:
            raise ValueError("Expected a validated plan")
        run = uuid4()
        self._latest = run
        self._plans[run] = plan
        self._states[run] = "simulated"
        return run

    def summary(self, owner, run):
        plan = self._plans.get(run)
        if plan and owner == plan.owner:
            state = self._states[run]
            if state == "approved" and run != self._latest:
                state = "stale"
            return run, plan.node, state, len(plan.changes)
        return None

    def approve(self, owner, run):
        if run != self._latest or self._states.get(run) != "simulated":
            return False
        plan = self._plans[run]
        if owner != plan.owner or not plan.changes or "needs-verification" in self._states.values():
            return False
        self._states[run] = "approved"
        return True

    def claim(self, run, fresh):
        state = self._states.get(run)
        if state in ("stale", "needs-verification"):
            return "replay"
        if state != "approved":
            return "not-approved"
        if run != self._latest or type(fresh) is not Plan or self._plans[run] != fresh:
            self._states[run] = "stale"
            return "stale"
        # A crash just after intent and a lost reply leave the same evidence.
        self._states[run] = "needs-verification"
        return "intent"


FIRST = Change("a", 30, "EUR", "r1")
SECOND = Change("b", 70, "EUR", "r2")
PLAN = Plan("owner", "node", "routine-v1", "period-1", "default", (FIRST, SECOND))


class RoutinePreview(unittest.TestCase):
    def setUp(self):
        self.runs = Runs()
        self.run = self.runs.simulate(PLAN)

    def test_incomplete_or_inexact_values_cannot_form_an_approvable_plan(self):
        for fields in (
            {"node": ""}, {"owner": " "}, {"revision": None}, {"scope": []},
            {"changes": (FIRST, "unknown")}, {"changes": iter((FIRST,))},
            {"evaluated_at": []},
        ):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                replace(PLAN, **fields)
        for fields in ({"minor_units": 30.0}, {"evidence_revision": []}, {"currency": ""}):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                replace(FIRST, **fields)

    def test_malformed_preview_does_not_replace_the_current_approval(self):
        self.assertTrue(self.runs.approve("owner", self.run))
        with self.assertRaises(ValueError):
            self.runs.simulate({"owner": "owner", "node": "node", "changes": [FIRST]})
        self.assertEqual(self.runs.summary("owner", self.run), (self.run, "node", "approved", 2))

    def test_non_plan_fresh_read_is_stale(self):
        self.assertTrue(self.runs.approve("owner", self.run))
        self.assertEqual(self.runs.claim(self.run, dict(vars(PLAN))), "stale")
        self.assertEqual(self.runs.claim(self.run, PLAN), "replay")

    def test_a_read_only_result_never_needs_or_grants_write_access(self):
        empty = self.runs.simulate(replace(PLAN, changes=()))
        self.assertEqual(self.runs.summary("owner", empty), (empty, "node", "simulated", 0))
        self.assertFalse(self.runs.approve("owner", empty))
        self.assertFalse(self.runs.approve("owner", self.run))
        self.assertEqual(self.runs.claim(empty, PLAN), "not-approved")

    def test_only_the_owner_can_see_the_summary_or_approve_the_preview(self):
        self.assertIsNone(self.runs.summary("other", self.run))
        self.assertFalse(self.runs.approve("other", self.run))
        self.assertEqual(self.runs.claim(self.run, PLAN), "not-approved")
        self.assertEqual(self.runs.summary("owner", self.run), (self.run, "node", "simulated", 2))

    def test_a_new_simulation_never_inherits_even_an_identical_approval(self):
        self.assertTrue(self.runs.approve("owner", self.run))
        new = self.runs.simulate(PLAN)
        self.assertNotEqual(new, self.run)
        self.assertEqual(self.runs.summary("owner", self.run), (self.run, "node", "stale", 2))
        self.assertEqual(self.runs.claim(new, PLAN), "not-approved")
        self.assertEqual(self.runs.claim(self.run, PLAN), "stale")
        self.assertTrue(self.runs.approve("owner", new))
        self.assertFalse(self.runs.approve("owner", new))
        self.assertEqual(self.runs.summary("owner", new), (new, "node", "approved", 2))
        self.assertEqual(self.runs.claim(new, PLAN), "intent")

    def test_changed_or_unavailable_inputs_spend_the_approval_without_an_intent(self):
        for fresh in (
            None,
            replace(PLAN, owner="other"),
            replace(PLAN, node="other"),
            replace(PLAN, revision="routine-v2"),
            replace(PLAN, scope="period-2"),
            replace(PLAN, override="exception"),
            replace(PLAN, changes=(replace(FIRST, target="c"), SECOND)),
            replace(PLAN, changes=(replace(FIRST, minor_units=31), SECOND)),
            replace(PLAN, changes=(replace(FIRST, currency="USD"), SECOND)),
            replace(PLAN, changes=(replace(FIRST, evidence_revision="r3"), SECOND)),
            replace(PLAN, changes=(FIRST, SECOND, SECOND)),
        ):
            with self.subTest(fresh=fresh):
                run = self.runs.simulate(PLAN)
                self.assertTrue(self.runs.approve("owner", run))
                self.assertEqual(self.runs.claim(run, fresh), "stale")
                self.assertEqual(self.runs.claim(run, PLAN), "replay")
                self.assertFalse(self.runs.approve("owner", run))
                self.assertEqual(self.runs.summary("owner", run), (run, "node", "stale", 2))

    def test_same_total_different_split_cannot_replace_the_approved_snapshot(self):
        rows = [FIRST, SECOND]
        run = self.runs.simulate(replace(PLAN, changes=rows))
        self.assertTrue(self.runs.approve("owner", run))
        rows[:] = [replace(FIRST, minor_units=70), replace(SECOND, minor_units=30)]
        self.assertEqual(self.runs.claim(run, replace(PLAN, changes=rows)), "stale")

    def test_only_display_order_and_recomputation_time_can_change(self):
        self.assertTrue(self.runs.approve("owner", self.run))
        fresh = replace(PLAN, changes=(SECOND, FIRST), evaluated_at=42)
        self.assertEqual(self.runs.claim(self.run, fresh), "intent")

    def test_an_intent_without_proof_blocks_replay_and_new_attempts(self):
        self.assertTrue(self.runs.approve("owner", self.run))
        self.assertEqual(self.runs.claim(self.run, PLAN), "intent")
        self.assertEqual(self.runs.claim(self.run, PLAN), "replay")
        self.assertFalse(self.runs.approve("owner", self.run))
        new = self.runs.simulate(PLAN)
        self.assertFalse(self.runs.approve("owner", new))
        self.assertEqual(self.runs.claim(new, PLAN), "not-approved")
        self.assertEqual(
            self.runs.summary("owner", self.run), (self.run, "node", "needs-verification", 2)
        )


if __name__ == "__main__":
    unittest.main()
