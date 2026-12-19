"""Synthetic preview examples only. No Fronde data, I/O or transfer protocol.

Pair identifiers denote pairing generations, not node tokens. The owner role
models User with no other author. A match never hands off a writer: ordinary
archiving is reversible and cannot provide that guarantee.
"""

from dataclasses import dataclass, fields, is_dataclass, replace
from hashlib import sha256
from types import SimpleNamespace
import unittest


@dataclass(frozen=True)
class Selection:
    owner: str
    source: str
    thread: str
    revision: str
    destination: str
    source_pair: str
    destination_pair: str


@dataclass(frozen=True)
class Grant:
    """One node's independent decision, not a credential."""

    node: str
    selection: Selection


@dataclass(frozen=True)
class SourceRead:
    """Source observations for the same selection as its read decision."""

    grant: Grant
    status: str
    open_requests: int


@dataclass(frozen=True)
class Attachment:
    id: str
    name: str
    media_type: str
    size: int


@dataclass(frozen=True)
class Entry:
    seq: int
    at: int
    kind: str  # Owner message, assistant chunk or successful turn end.
    text: str = ""
    files: tuple[tuple[Attachment, bytes], ...] = ()


@dataclass(frozen=True)
class Preview:
    selection: Selection
    entries: int
    messages: int
    attachments: int
    total_bytes: int
    manifest: tuple


# Small example bounds, not product limits.
MAX_ENTRIES = 4
MAX_FILES = 2


def matches(expected, actual):
    """The freshly validated snapshot fixes the type and shape at every level."""
    if type(actual) is not type(expected):
        return False
    if type(expected) is tuple:
        return len(actual) == len(expected) and all(
            matches(left, right) for left, right in zip(expected, actual)
        )
    if is_dataclass(expected):
        return all(
            matches(getattr(expected, f.name), getattr(actual, f.name))
            for f in fields(expected)
        )
    return expected == actual


def label(value):
    return type(value) is str and bool(value.strip())


def preview(selection, entries, read, receive, *, limit):
    """Count complete synthetic turns. Keep order and metadata, not message or file bodies."""
    if type(selection) is not Selection or not all(
        label(getattr(selection, f.name)) for f in fields(Selection)
    ):
        raise ValueError("Incomplete selection")
    if selection.source == selection.destination:
        raise ValueError("Choose a different node")
    expected = (Grant(selection.source, selection), Grant(selection.destination, selection))
    read_grant = read.grant if type(read) is SourceRead else read
    if not matches(expected, (read_grant, receive)):
        raise PermissionError("Both nodes must authorize this selection")
    # A complete log prefix may still be the latest one while a new turn is queued.
    if type(read) is not SourceRead or not matches("done", read.status):
        raise ValueError("The source must report a successfully completed turn")
    if not matches(0, read.open_requests):
        raise ValueError("The source must report zero open requests")
    if type(limit) is not int or limit < 0:
        raise ValueError("Invalid byte limit")
    if type(entries) is not tuple or not entries or len(entries) > MAX_ENTRIES:
        raise ValueError("Expected a bounded, nonempty history tuple")

    messages = total = 0
    manifest = []
    seen = set()

    def digest(data):
        nonlocal total
        total += len(data)
        if total > limit:
            raise ValueError("Combined size exceeds the limit")
        return sha256(data).digest()

    previous = "done"
    for seq, entry in enumerate(entries, start=1):
        if type(entry) is not Entry or type(entry.kind) is not str or type(entry.files) is not tuple:
            raise ValueError("Invalid history entry")
        if type(entry.seq) is not int or entry.seq != seq or type(entry.at) is not int:
            raise ValueError("Invalid position or timestamp")
        if type(entry.text) is not str or len(entry.text) > limit:
            raise ValueError("Invalid or oversized text")
        if entry.kind == "owner":
            if previous != "done" or not (entry.text.strip() or entry.files):
                raise ValueError("Unexpected or empty owner message")
            messages += 1
        elif previous == "done" or entry.files:
            raise ValueError("Only the owner can start a turn or attach files")
        elif entry.kind == "assistant":
            # Consecutive chunks are one reply, as in the chat.
            if previous == "owner":
                messages += 1
        elif entry.kind != "done" or entry.text:
            raise ValueError("Unsupported entry")

        if len(seen) + len(entry.files) > MAX_FILES:
            raise ValueError("Too many attachments")
        text_hash = digest(entry.text.encode("utf-8"))
        files = []
        for pair in entry.files:
            if type(pair) is not tuple or len(pair) != 2:
                raise ValueError("Expected attachment metadata and bytes")
            file, body = pair
            if type(file) is not Attachment or not all(
                label(part) for part in (file.id, file.name, file.media_type)
            ):
                raise ValueError("Incomplete attachment metadata")
            if file.id in seen or type(file.size) is not int:
                raise ValueError("Duplicate attachment or invalid size")
            if type(body) is not bytes or len(body) != file.size:
                raise ValueError("Incomplete attachment")
            seen.add(file.id)
            files.append((replace(file), digest(body)))
        manifest.append((seq, entry.at, entry.kind, text_hash, tuple(files)))
        previous = entry.kind

    if previous != "done":
        raise ValueError("Unfinished turn")
    return Preview(replace(selection), len(entries), messages, len(seen), total, tuple(manifest))


def verify(approved, selection, entries, read, receive, *, limit):
    """Recompute with fresh decisions. A match confers no right to write."""
    current = preview(selection, entries, read, receive, limit=limit)
    if not matches(current, approved):
        raise ValueError("Preview changed")
    return current


def decisions_for(choice):
    read = SourceRead(Grant(choice.source, choice), "done", 0)
    return read, Grant(choice.destination, choice)


CHOICE = Selection("owner", "laptop", "thread-2", "r1", "desktop", "pair-a", "pair-b")
READ, RECEIVE = decisions_for(CHOICE)
X = Attachment("a" * 32, "x.txt", "text/plain", 1)
YZ = Attachment("b" * 32, "yz.txt", "text/plain", 2)
OWNER = Entry(1, 100, "owner", "Ça", ((X, b"x"), (YZ, b"yz")))
CHUNK_O = Entry(2, 101, "assistant", "O")
CHUNK_K = Entry(3, 102, "assistant", "K")
DONE = Entry(4, 103, "done")
ITEMS = (OWNER, CHUNK_O, CHUNK_K, DONE)


class Label(str):
    """A string subtype, not a plain value."""


class ThreadMovePreview(unittest.TestCase):
    def setUp(self):
        self.approved = preview(CHOICE, ITEMS, READ, RECEIVE, limit=8)

    def test_a_read_grant_alone_does_not_establish_that_the_thread_is_idle(self):
        grant_only = Grant("laptop", CHOICE)
        with self.assertRaises(ValueError):
            preview(CHOICE, ITEMS, grant_only, RECEIVE, limit=8)
        with self.assertRaises(ValueError):
            verify(self.approved, CHOICE, ITEMS, grant_only, RECEIVE, limit=8)

    def test_completed_history_does_not_override_the_current_source_status(self):
        for status in (
            "queued", "running", "idle", "failed", "cancelled", "unknown", None, Label("done"),
        ):
            read = replace(READ, status=status)
            with self.subTest(status=status):
                with self.assertRaises(ValueError):
                    preview(CHOICE, ITEMS, read, RECEIVE, limit=8)
                with self.assertRaises(ValueError):
                    verify(self.approved, CHOICE, ITEMS, read, RECEIVE, limit=8)

    def test_a_new_request_or_unknown_request_count_blocks_even_an_unchanged_preview(self):
        for count in (1, None, -1, False, 0.0):
            read = replace(READ, open_requests=count)
            with self.subTest(count=count):
                with self.assertRaises(ValueError):
                    preview(CHOICE, ITEMS, read, RECEIVE, limit=8)
                with self.assertRaises(ValueError):
                    verify(self.approved, CHOICE, ITEMS, read, RECEIVE, limit=8)

    def test_exact_limit_counts_chunks_as_one_reply_and_all_utf8_and_file_bytes(self):
        p = self.approved
        self.assertEqual((p.entries, p.messages, p.attachments, p.total_bytes), (4, 2, 2, 8))
        self.assertEqual(verify(p, CHOICE, ITEMS, READ, RECEIVE, limit=8), p)
        with self.assertRaises(ValueError):
            preview(CHOICE, ITEMS, READ, RECEIVE, limit=7)
        with self.assertRaises(ValueError):
            verify(p, CHOICE, ITEMS, READ, RECEIVE, limit=7)

    def test_last_multibyte_character_or_file_must_also_fit(self):
        for first, limit in ((replace(OWNER, files=()), 2), (OWNER, 5)):
            entries = (first, replace(DONE, seq=2))
            with self.subTest(first=first), self.assertRaises(ValueError):
                preview(CHOICE, entries, READ, RECEIVE, limit=limit)

    def test_requires_an_integer_byte_budget(self):
        with self.assertRaises(ValueError):
            preview(CHOICE, ITEMS, READ, RECEIVE, limit=float("nan"))

    def test_text_alone_has_no_attachment(self):
        entries = (Entry(1, 100, "owner", "OK"), replace(DONE, seq=2))
        p = preview(CHOICE, entries, READ, RECEIVE, limit=2)
        self.assertEqual((p.entries, p.messages, p.attachments, p.total_bytes), (2, 1, 0, 2))

    def test_empty_incomplete_or_discontinuous_history_is_not_a_preview(self):
        for entries in (
            (), ITEMS[:-1], ITEMS[1:], (OWNER, CHUNK_K, DONE), (OWNER, CHUNK_K, CHUNK_O, DONE),
            (Entry(1, 100, "owner"), replace(DONE, seq=2)),
            (Entry(1, 100, "assistant", "OK"), replace(DONE, seq=2)),
            (OWNER, CHUNK_O, Entry(3, 102, "done"), DONE),
            (OWNER, replace(CHUNK_O, kind="owner"), CHUNK_K, DONE),
            (replace(OWNER, files=()), replace(CHUNK_O, files=OWNER.files[:1]), CHUNK_K, DONE),
            (OWNER, CHUNK_O, CHUNK_K, replace(DONE, text="ignored")),
        ):
            with self.subTest(entries=entries), self.assertRaises(ValueError):
                preview(CHOICE, entries, READ, RECEIVE, limit=100)

    def test_unsupported_items_refuse_the_whole_preview(self):
        for kind in ("session", "tool", "thought", "request", "archived", "other"):
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                invalid = (OWNER, replace(CHUNK_O, kind=kind, text=""), CHUNK_K, DONE)
                preview(CHOICE, invalid, READ, RECEIVE, limit=8)

    def test_zero_bytes_still_consume_file_and_entry_slots(self):
        files = tuple((replace(X, id=c * 32, size=0), b"") for c in "abc")
        owner = replace(OWNER, text="", files=files[:2])
        empty = (owner, replace(CHUNK_O, text=""), replace(CHUNK_K, text=""), DONE)
        p = preview(CHOICE, empty, READ, RECEIVE, limit=0)
        self.assertEqual((p.entries, p.attachments, p.total_bytes), (4, 2, 0))
        with self.assertRaises(ValueError):
            preview(CHOICE, (replace(owner, files=files), *empty[1:]), READ, RECEIVE, limit=0)
        extra = (*empty[:3], Entry(4, 103, "assistant"), replace(DONE, seq=5))
        with self.assertRaises(ValueError):
            preview(CHOICE, extra, READ, RECEIVE, limit=0)

    def test_caps_and_file_identity_span_turns(self):
        middle = Entry(2, 101, "done")
        last = Entry(3, 102, "owner", "OK")
        entries = (OWNER, middle, last, DONE)
        approved = preview(CHOICE, entries, READ, RECEIVE, limit=8)
        split = (
            replace(OWNER, files=OWNER.files[:1]), middle,
            replace(last, files=OWNER.files[1:]), DONE,
        )
        with self.assertRaises(ValueError):
            verify(approved, CHOICE, split, READ, RECEIVE, limit=8)
        extra = ((replace(X, id="c" * 32, size=0), b""),)
        with self.assertRaises(ValueError):
            extra_turn = (OWNER, middle, replace(last, files=extra), DONE)
            preview(CHOICE, extra_turn, READ, RECEIVE, limit=8)

    def test_role_changes_fail_even_with_identical_text_at_every_position(self):
        entries = (OWNER, replace(CHUNK_O, text=""), replace(CHUNK_K, text="OK"), DONE)
        changed = (OWNER, Entry(2, 101, "done"), Entry(3, 102, "owner", "OK"), DONE)
        approved = preview(CHOICE, entries, READ, RECEIVE, limit=8)
        other = preview(CHOICE, changed, READ, RECEIVE, limit=8)
        counts = (other.entries, other.messages, other.attachments, other.total_bytes)
        self.assertEqual(counts, (4, 2, 2, 8))
        with self.assertRaises(ValueError):
            verify(approved, CHOICE, changed, READ, RECEIVE, limit=8)

    def test_selection_and_grants_require_plain_typed_fields(self):
        class OtherSelection(Selection):
            pass

        for choice in (OtherSelection(**vars(CHOICE)), replace(CHOICE, owner=Label("owner"))):
            read, receive = decisions_for(choice)
            with self.subTest(choice=choice), self.assertRaises(ValueError):
                preview(choice, ITEMS, read, receive, limit=8)
        for read in (
            replace(READ, grant=Grant(Label("laptop"), CHOICE)),
            replace(READ, grant=Grant("laptop", replace(CHOICE, thread=Label("thread-2")))),
        ):
            with self.subTest(read=read), self.assertRaises(PermissionError):
                verify(self.approved, CHOICE, ITEMS, read, RECEIVE, limit=8)

    def test_only_plain_immutable_history_can_enter_a_preview(self):
        class Body(bytes):
            pass

        for first in (
            SimpleNamespace(**vars(OWNER)),
            replace(OWNER, kind=Label("owner")),
            replace(OWNER, text=Label("Ça")),
            replace(OWNER, files=list(OWNER.files)),
            replace(OWNER, files=([X, b"x"],)),
            replace(OWNER, files=((SimpleNamespace(**vars(X)), b"x"),)),
            replace(OWNER, files=((replace(X, name=Label("x.txt")), b"x"),)),
            replace(OWNER, files=((X, Body(b"x")),)),
        ):
            with self.subTest(first=first), self.assertRaises(ValueError):
                preview(CHOICE, (first, *ITEMS[1:]), READ, RECEIVE, limit=8)
        with self.assertRaises(ValueError):
            preview(CHOICE, list(ITEMS), READ, RECEIVE, limit=8)

    def test_preview_keeps_its_own_selection_and_attachment_records(self):
        self.assertIsNot(self.approved.selection, CHOICE)
        files = self.approved.manifest[0][4]
        for (stored, _), (original, _) in zip(files, OWNER.files, strict=True):
            self.assertIsNot(stored, original)

    def test_a_matching_prefix_is_not_a_complete_manifest(self):
        manifest = self.approved.manifest
        row, *rest = manifest
        for wrong in (
            manifest[:-1], (*manifest, row), (row[:-1], *rest), ((*row, ()), *rest),
            ((*row[:4], row[4][:-1]), *rest),
        ):
            staged = replace(self.approved, manifest=wrong)
            with self.subTest(manifest=wrong), self.assertRaises(ValueError):
                verify(staged, CHOICE, ITEMS, READ, RECEIVE, limit=8)

    def test_an_equal_value_of_the_wrong_type_is_not_the_approved_snapshot(self):
        class OtherRow(tuple):
            pass

        approved = self.approved
        row, *rest = approved.manifest
        seq, at, kind, text_hash, files = row
        (file, body_hash), second = files
        for wrong in (
            OtherRow(row),
            (True, at, kind, text_hash, files),
            (seq, float(at), kind, text_hash, files),
            (seq, at, Label(kind), text_hash, files),
            (seq, at, kind, bytearray(text_hash), files),
            (*row[:4], ((replace(file, size=True), body_hash), second)),
            (*row[:4], ((file, bytearray(body_hash)), second)),
        ):
            staged = replace(approved, manifest=(wrong, *rest))
            with self.subTest(row=wrong), self.assertRaises(ValueError):
                verify(staged, CHOICE, ITEMS, READ, RECEIVE, limit=8)
        other = replace(approved, selection=replace(CHOICE, owner=Label("owner")))
        with self.assertRaises(ValueError):
            verify(other, CHOICE, ITEMS, READ, RECEIVE, limit=8)

    def test_missing_or_mutable_metadata_cannot_enter_the_manifest(self):
        for first in (
            replace(OWNER, seq=True), replace(OWNER, at=[]),
            replace(OWNER, files=((replace(X, name=[]), b"x"),)),
            replace(OWNER, files=((replace(X, id=""), b"x"),)),
            replace(OWNER, files=((replace(X, media_type=""), b"x"),)),
            replace(OWNER, files=((replace(X, size=True), b"x"),)),
        ):
            with self.subTest(first=first), self.assertRaises(ValueError):
                preview(CHOICE, (first, CHUNK_O, CHUNK_K, DONE), READ, RECEIVE, limit=8)

    def test_duplicate_missing_or_misreported_files_are_not_silently_skipped(self):
        for files in (
            ((X, b"x"), (X, b"x")), ((YZ, b"y"),), ((X, b"xy"),),
            ((X, "path"),), ((X, bytearray(b"x")),),
        ):
            with self.subTest(files=files), self.assertRaises(ValueError):
                invalid = (replace(OWNER, files=files), *ITEMS[1:])
                preview(CHOICE, invalid, READ, RECEIVE, limit=8)

    def test_requires_an_explicit_distinct_destination_and_complete_selection(self):
        for part in fields(Selection):
            other = replace(CHOICE, **{part.name: " "})
            read, receive = decisions_for(other)
            with self.subTest(field=part.name), self.assertRaises(ValueError):
                preview(other, ITEMS, read, receive, limit=8)
        same = replace(CHOICE, destination=CHOICE.source)
        with self.assertRaises(ValueError):
            preview(same, ITEMS, *decisions_for(same), limit=8)

    def test_both_nodes_must_still_authorize_the_exact_selection(self):
        for read, receive in ((None, RECEIVE), (READ, None), (READ, READ), (RECEIVE, RECEIVE)):
            with self.subTest(read=read, receive=receive):
                with self.assertRaises(PermissionError):
                    preview(CHOICE, ITEMS, read, receive, limit=8)
                with self.assertRaises(PermissionError):
                    verify(self.approved, CHOICE, ITEMS, read, receive, limit=8)

    def test_repairing_or_changing_the_selection_requires_fresh_grants_and_confirmation(self):
        for part in fields(Selection):
            other = replace(CHOICE, **{part.name: "different"})
            read, receive = decisions_for(other)
            with self.subTest(field=part.name):
                with self.assertRaises(PermissionError):
                    preview(other, ITEMS, READ, receive, limit=8)
                with self.assertRaises(PermissionError):
                    preview(other, ITEMS, read, RECEIVE, limit=8)
                with self.assertRaises(ValueError):
                    verify(self.approved, other, ITEMS, read, receive, limit=8)

    def test_same_size_and_counts_do_not_verify_staged_contents_or_metadata(self):
        for first in (
            replace(OWNER, text="Caa"),
            replace(OWNER, at=99),
            replace(OWNER, files=OWNER.files[::-1]),
            replace(OWNER, files=((X, b"z"), (YZ, b"yz"))),
            replace(OWNER, files=((replace(X, id="c" * 32), b"x"), (YZ, b"yz"))),
            replace(OWNER, files=((replace(X, name="z.txt"), b"x"), (YZ, b"yz"))),
            replace(OWNER, files=((replace(X, media_type="text/csv"), b"x"), (YZ, b"yz"))),
        ):
            with self.subTest(first=first), self.assertRaises(ValueError):
                verify(self.approved, CHOICE, (first, *ITEMS[1:]), READ, RECEIVE, limit=8)
        for left, right in (("K", "O"), ("OK", "")):
            changed = (OWNER, replace(CHUNK_O, text=left), replace(CHUNK_K, text=right), DONE)
            with self.subTest(chunks=(left, right)), self.assertRaises(ValueError):
                verify(self.approved, CHOICE, changed, READ, RECEIVE, limit=8)

    def test_recompute_every_count(self):
        for name in ("entries", "messages", "attachments", "total_bytes"):
            for value in (0, float(getattr(self.approved, name))):
                wrong = replace(self.approved, **{name: value})
                with self.subTest(count=name, value=value), self.assertRaises(ValueError):
                    verify(wrong, CHOICE, ITEMS, READ, RECEIVE, limit=8)


if __name__ == "__main__":
    unittest.main()
