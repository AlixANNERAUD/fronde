"""Offline proposal for Simple mode, not a feature or a wire format.

The node knows StartedBy, unlike today's ThreadSummary. Only its variant matters,
never a title prefix, schedule ID, task, or a guess from an idle thread's status.
Direct owner access is a server decision, not inferred from Hello.user. A live
home means Simple mode's main conversation after replay and its matching list.
"""

from dataclasses import dataclass, replace
import unittest


@dataclass(frozen=True)
class Thread:
    id: int
    updated_at: int  # Synthetic UTC seconds of last activity, not a completion time.
    starter: str
    parent: int | None = None
    archived: bool = False
    title: str = "Planning : private title"
    open_requests: int = 0


@dataclass(frozen=True, eq=False)
class Button:
    updated_at: int


class Activity:
    def __init__(self):
        self.bind()

    def bind(self, node=None, *, direct=False, authenticated_owner=False):
        # A fresh binding per hello, even for the same owner on the same node.
        self._stream = object()
        known = type(node) is str and bool(node.strip())
        self._eligible = known and direct is True and authenticated_owner is True
        self._recent = []
        self._targets = {}
        return self._stream

    def listed(self, stream, threads, *, live_home):
        if stream is not self._stream:
            return
        expanded = bool(self._targets)
        self._recent = []
        self._targets = {}
        if not self._eligible or live_home is not True:
            return
        if any(type(t.id) is not int or type(t.updated_at) is not int for t in threads):
            return
        if len({t.id for t in threads}) != len(threads) or not any(
            t.id == 1 and t.archived is False for t in threads
        ):
            return
        recent = [
            (t.updated_at, t.id) for t in threads
            if t.id > 1 and t.parent is None and t.starter == "schedule" and t.archived is False
        ]
        self._recent = sorted(recent, reverse=True)[:3]
        if expanded:
            self.expand()

    @property
    def heading(self):
        return "Activité planifiée" if self._recent else None

    @property
    def buttons(self):
        return tuple(self._targets)

    def expand(self):
        self._targets = {Button(at): thread for at, thread in self._recent}
        return self.buttons

    def click(self, button):
        # Internal navigation only. Never resolve a stale click by position or time.
        return self._targets.get(button)


HOME = Thread(1, 0, "user")
RUN = Thread(2, 20, "schedule", title="Renamed by the owner")


class ScheduledActivity(unittest.TestCase):
    def setUp(self):
        self.view = Activity()
        self.assertIsNone(self.view.heading)
        self.stream = self.view.bind("A", direct=True, authenticated_owner=True)

    def one_button(self):
        buttons = self.view.expand()
        self.assertEqual(len(buttons), 1)
        return buttons[0]

    def test_only_a_live_simple_home_on_a_direct_owner_connection(self):
        self.assertIsNone(self.view.heading)
        for node, direct, owner, live, rows in (
            ("A", False, True, True, [HOME, RUN]),
            ("A", True, False, True, [HOME, RUN]),
            (None, True, True, True, [HOME, RUN]),
            (" ", True, True, True, [HOME, RUN]),
            ("A", True, True, False, [HOME, RUN]),
            ("A", True, True, True, [RUN]),
            ("A", True, True, True, [HOME, RUN, replace(RUN, starter="user")]),
            ("A", True, True, True, [HOME, replace(RUN, updated_at="private")]),
        ):
            with self.subTest(node=node, direct=direct, owner=owner, live=live, rows=rows):
                stream = self.view.bind(node, direct=direct, authenticated_owner=owner)
                self.view.listed(stream, rows, live_home=live)
                self.assertIsNone(self.view.heading)
                self.assertEqual(self.view.expand(), ())

    def test_filter_before_limiting_and_keep_equal_times_distinct(self):
        rows = [
            HOME, RUN, Thread(3, 10, "schedule"), Thread(4, 30, "schedule"),
            Thread(5, 30, "schedule"), Thread(6, 40, "schedule", archived=True),
            Thread(7, 50, "schedule", parent=2), Thread(8, 60, "user"),
            Thread(9, 70, "mcp"), Thread(10, 80, "thread", parent=2),
        ]
        self.view.listed(self.stream, rows, live_home=True)
        self.assertEqual(self.view.heading, "Activité planifiée")
        self.assertEqual(self.view.buttons, ())
        buttons = self.view.expand()
        self.assertIsNone(self.view.click(Button(30)))
        self.assertEqual([vars(b) for b in buttons], [{"updated_at": t} for t in (30, 30, 20)])
        self.assertEqual([self.view.click(b) for b in buttons], [5, 4, 2])

    def test_pending_decisions_neither_create_nor_multiply_activity(self):
        pending = Thread(3, 40, "user", open_requests=1)
        self.view.listed(self.stream, [HOME, pending], live_home=True)
        self.assertIsNone(self.view.heading)
        for count in (0, 3):
            run = replace(RUN, open_requests=count)
            self.view.listed(self.stream, [HOME, pending, run], live_home=True)
            button = self.one_button()
            self.assertEqual(vars(button), {"updated_at": 20})
            self.assertEqual(self.view.click(button), RUN.id)
            self.assertEqual(run.open_requests, count)

    def test_disconnect_switch_and_return_require_a_fresh_list_and_manual_open(self):
        self.view.listed(self.stream, [HOME, RUN], live_home=True)
        old = self.one_button()
        for node in (None, "B", "A"):
            current = self.view.bind(node, direct=True, authenticated_owner=True)
            self.view.listed(self.stream, [HOME, RUN], live_home=True)
            self.assertIsNone(self.view.heading)
            self.assertEqual(self.view.buttons, ())
            self.assertIsNone(self.view.click(old))
            if node:
                self.view.listed(current, [HOME, RUN], live_home=True)
                self.assertEqual(self.view.buttons, ())
                self.assertEqual(self.view.click(self.one_button()), RUN.id)
                self.assertIsNone(self.view.click(old))

    def test_withdrawal_invalidates_a_click_even_after_restoration(self):
        for rows in (
            [HOME], [HOME, replace(RUN, archived=True)], [HOME, replace(RUN, starter="user")]
        ):
            self.view.listed(self.stream, [HOME, RUN], live_home=True)
            button = self.one_button()
            self.view.listed(self.stream, rows, live_home=True)
            self.assertIsNone(self.view.heading)
            self.view.listed(self.stream, [HOME, RUN], live_home=True)
            self.assertIsNone(self.view.click(button))

    def test_an_expanded_list_can_refresh_without_retargeting_an_old_click(self):
        self.view.listed(self.stream, [HOME, RUN], live_home=True)
        old = self.one_button()
        self.view.listed(self.stream, [HOME, replace(RUN, id=3)], live_home=True)
        self.assertIsNone(self.view.click(old))
        self.assertEqual(len(self.view.buttons), 1)
        refreshed = self.view.buttons[0]
        self.assertEqual(self.view.click(refreshed), 3)
        self.view.listed(self.stream, [HOME, RUN], live_home=False)
        self.assertIsNone(self.view.heading)
        self.assertIsNone(self.view.click(refreshed))


if __name__ == "__main__":
    unittest.main()
