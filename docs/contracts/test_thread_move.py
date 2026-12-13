"""Synthetic preview examples only. No Fronde data, I/O or transfer protocol."""

from dataclasses import astuple, dataclass, fields, replace
from hashlib import sha256
import unittest


@dataclass(frozen=True)
class Selection:
    owner: str
    source: str
    thread: str
    revision: str
    destination: str


@dataclass(frozen=True)
class Preview:
    selection: Selection
    messages: int
    attachments: int
    total_bytes: int
    manifest: tuple[tuple[str, bytes], ...]


def preview(selection, items, *, limit):
    """Summarize synthetic items in order. The limit covers their contents only."""
    if not all(part.strip() for part in astuple(selection)):
        raise ValueError("Incomplete selection")
    if selection.source == selection.destination:
        raise ValueError("Choose a different node")

    messages = attachments = total = 0
    manifest = []
    for kind, value in items:
        if kind == "message" and isinstance(value, str):
            data = value.encode("utf-8")
            messages += 1
        elif kind == "attachment" and isinstance(value, bytes):
            data = value
            attachments += 1
        else:
            raise ValueError("Unsupported item")
        total += len(data)
        if total > limit:
            raise ValueError("Combined size exceeds the limit")
        manifest.append((kind, sha256(data).digest()))
    return Preview(selection, messages, attachments, total, tuple(manifest))


CHOICE = Selection("owner", "laptop", "thread-1", "r1", "desktop")
ITEMS = (("message", "Ça"), ("attachment", b"x"), ("message", "OK"), ("attachment", b"yz"))


class ThreadMovePreview(unittest.TestCase):
    def test_exact_limit_counts_utf8_bytes_and_all_files(self):
        result = preview(CHOICE, ITEMS, limit=8)
        self.assertIsNotNone(result)
        self.assertEqual((result.messages, result.attachments, result.total_bytes), (2, 2, 8))

    def test_text_alone_has_no_attachment(self):
        result = preview(CHOICE, (("message", "OK"),), limit=2)
        self.assertIsNotNone(result)
        self.assertEqual((result.messages, result.attachments, result.total_bytes), (1, 0, 2))

    def test_small_items_can_together_exceed_the_limit(self):
        with self.assertRaises(ValueError):
            preview(CHOICE, ITEMS, limit=7)

    def test_requires_an_explicit_distinct_destination_and_complete_selection(self):
        for part in fields(Selection):
            with self.subTest(field=part.name), self.assertRaises(ValueError):
                preview(replace(CHOICE, **{part.name: ""}), ITEMS, limit=8)
        for destination in (CHOICE.source, " "):
            with self.subTest(destination=destination), self.assertRaises(ValueError):
                preview(replace(CHOICE, destination=destination), ITEMS, limit=8)

    def test_an_unsupported_item_refuses_the_whole_preview(self):
        for item in (("session", b"x"), ("tool", "x"), ("attachment", "path"), ("other", b"x")):
            with self.subTest(item=item), self.assertRaises(ValueError):
                preview(CHOICE, ITEMS + (item,), limit=100)

    def test_a_preview_cannot_be_reused_for_another_selection_or_revision(self):
        original = preview(CHOICE, ITEMS, limit=8)
        for part in fields(Selection):
            with self.subTest(field=part.name):
                other = replace(CHOICE, **{part.name: "different"})
                self.assertNotEqual(original, preview(other, ITEMS, limit=8))

    def test_same_size_and_counts_do_not_verify_staged_contents(self):
        original = preview(CHOICE, ITEMS, limit=8)
        self.assertEqual(original, preview(CHOICE, ITEMS, limit=8))
        for staged in (
            (ITEMS[0], ("attachment", b"z"), *ITEMS[2:]),
            (*ITEMS[:2], ("message", "NO"), ITEMS[3]),
            (ITEMS[0], ("message", "x"), ("attachment", b"OK"), ITEMS[3]),
            ITEMS[2:] + ITEMS[:2],
        ):
            with self.subTest(staged=staged):
                self.assertNotEqual(original, preview(CHOICE, staged, limit=8))


if __name__ == "__main__":
    unittest.main()
