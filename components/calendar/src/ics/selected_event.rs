//! Executable contract for a selected event, not an exported tool or a delivery path.
//! The existing list/get tools can skip an unreadable event. A private reminder must not
//! turn that omission into proof of deletion, nor use a stale start after a failed read.

use super::*;
use crate::backend::Settings;
use crate::caldav::Kind;
use crate::testing::{FakeServer, block_on, fixture};
use calcard::icalendar::ICalendarProperty as Prop;
use fronde_component::http::Transport;
use roxmltree::Node;
use url::Url;

#[derive(Debug, PartialEq, Eq)]
enum Read {
    Timed(DateTime<Utc>),
    Cancelled,
    Unsupported,
    Ambiguous,
    Unavailable,
    // A complete query with no exact match, not a deletion decision.
    Absent,
}

async fn selected<T: Transport + Clone>(settings: &Settings, http: T, uid: &str) -> Read {
    if uid.trim().is_empty() || uid.chars().any(char::is_control) {
        return Read::Unavailable;
    }
    let backend = settings.backend(http);
    match backend.events.uid_report(Kind::Event, uid).await {
        Ok(response) if response.status == 207 => {
            inspect(&response.body, settings, uid).unwrap_or(Read::Unavailable)
        }
        _ => Read::Unavailable,
    }
}

const DAV: &str = "DAV:";
const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";

// In a negative report, even a dropped response matters. Accept only the direct DAV
// hierarchy with one successful calendar-data value per resource. Never follow an href.
fn elements<'a, 'i>(node: Node<'a, 'i>) -> Option<Vec<Node<'a, 'i>>> {
    if node
        .children()
        .any(|n| n.is_text() && !n.text().unwrap_or_default().trim().is_empty())
    {
        return None;
    }
    Some(node.children().filter(Node::is_element).collect())
}

fn value<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let text = node.text()?;
    (node.children().count() == 1 && !text.trim().is_empty()).then_some(text)
}

fn calendar_data<'a>(response: Node<'a, '_>, collection: &Url) -> Option<&'a str> {
    let children = elements(response)?;
    let (href, groups) = children.split_first()?;
    if !response.has_tag_name((DAV, "response")) || !href.has_tag_name((DAV, "href")) {
        return None;
    }
    let member = collection.join(value(*href)?.trim()).ok()?;
    let (parent, name) = member.path().rsplit_once('/')?;
    if member.origin() != collection.origin()
        || parent != collection.path().trim_end_matches('/')
        || name.is_empty()
    {
        return None;
    }
    let mut data = None;
    for group in groups {
        let fields = elements(*group)?;
        let [prop, status] = fields.as_slice() else {
            return None;
        };
        if !group.has_tag_name((DAV, "propstat"))
            || !prop.has_tag_name((DAV, "prop"))
            || !status.has_tag_name((DAV, "status"))
        {
            return None;
        }
        let mut line = value(*status)?.split_ascii_whitespace();
        if !matches!(line.next(), Some("HTTP/1.1" | "HTTP/1.0" | "HTTP/2"))
            || line.next() != Some("200")
        {
            return None;
        }
        for item in elements(*prop)? {
            if item.has_tag_name((CALDAV, "calendar-data")) && data.is_none() {
                data = Some(value(item)?);
            } else if !item.has_tag_name((DAV, "getetag")) {
                return None;
            }
        }
    }
    data
}

// calcard deliberately recovers truncated input and reads only the first calendar.
// Validate the envelope before trusting a cancellation, a time, or a negative match.
fn calendar(ics: &str) -> Option<ICalendar> {
    let lines = unfold(ics);
    let mut stack = Vec::new();
    let mut started = false;
    for line in lines.lines().filter(|l| !l.is_empty()) {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("BEGIN") {
            if stack.is_empty() && (started || !value.eq_ignore_ascii_case("VCALENDAR")) {
                return None;
            }
            started = true;
            stack.push(value);
        } else if key.eq_ignore_ascii_case("END") {
            if !stack.pop()?.eq_ignore_ascii_case(value) {
                return None;
            }
        } else if stack.is_empty() {
            return None;
        }
    }
    if !stack.is_empty() {
        return None;
    }
    parse(ics).ok()
}

fn inspect(bytes: &[u8], settings: &Settings, uid: &str) -> Option<Read> {
    let doc = roxmltree::Document::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name((DAV, "multistatus")) {
        return None;
    }
    let mut result = Read::Absent;
    for response in elements(root)? {
        let cal = calendar(calendar_data(response, &settings.events_url)?)?;
        let mut events = top_level(&cal)
            .filter(|(_, c)| c.component_type.is_event())
            .peekable();
        events.peek()?;
        for (_, event) in events {
            if event.properties(&Prop::Uid).count() != 1 {
                return None;
            }
            if event.uid().filter(|s| !s.trim().is_empty())? == uid {
                result = match result {
                    Read::Absent => classify(&cal, event, settings.tz).unwrap_or(Read::Unavailable),
                    _ => Read::Ambiguous,
                };
            }
        }
    }
    Some(result)
}

fn classify(cal: &ICalendar, event: &ICalendarComponent, tz: Tz) -> Option<Read> {
    if event.is_recurrent_or_override()
        || event.has_property(&Prop::Exdate)
        || event.has_property(&Prop::Exrule)
    {
        return Some(Read::Unsupported);
    }
    match (event.properties(&Prop::Status).count(), event.status()) {
        (1, Some(ICalendarStatus::Cancelled)) => return Some(Read::Cancelled),
        (0, None) | (1, Some(ICalendarStatus::Confirmed | ICalendarStatus::Tentative)) => {}
        _ => return None,
    }
    let mut starts = event.properties(&Prop::Dtstart);
    let start = starts.next()?;
    if starts.next().is_some() || start.values.len() != 1 {
        return None;
    }
    let resolver = cal.build_tz_resolver();
    let date = start.values.first()?.as_partial_date_time()?;
    if date.has_time() && !date.has_zone() {
        // Unlike list rendering, a reminder cannot guess a zone for a floating time.
        resolver.resolve(start.tz_id()?)?;
    }
    Some(match entry_to_when(start, &resolver, tz)? {
        When::At(start) => Read::Timed(start),
        When::Date(_) => Read::Unsupported,
    })
}

fn read(server: &FakeServer, uid: &str) -> Read {
    let settings = Settings {
        events_url: "https://cal.test/events/".parse().unwrap(),
        reminders_url: "https://cal.test/tasks/".parse().unwrap(),
        // The Apple event carries its own Paris time zone, independent of this default.
        tz: Tz::UTC,
    };
    block_on(selected(&settings, server.clone(), uid))
}

fn multistatus(resources: &str) -> String {
    format!(
        r#"<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">{resources}</multistatus>"#
    )
}

fn resource(name: &str, ics: &str) -> String {
    format!(
        r#"<response><href>/events/{name}.ics</href><propstat>
<prop><getetag>"{name}"</getetag><C:calendar-data><![CDATA[{ics}]]></C:calendar-data></prop>
<status>HTTP/1.1 200 OK</status></propstat></response>"#
    )
}

fn event(uid: &str, fields: &str) -> String {
    format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:{uid}\n{fields}\nEND:VEVENT\nEND:VCALENDAR\n")
}

fn report(resources: &str, uid: &str) -> Read {
    let server = FakeServer::default();
    server.respond("REPORT", 207, multistatus(resources));
    read(&server, uid)
}

const START: &str = "DTSTART:20261120T090000Z";

#[test]
fn same_uid_can_move_to_another_href_and_date_without_a_range_or_expansion() {
    // Use fresh fakes: the first answer registered for a method always wins.
    for (name, start, expected) in [
        (
            "old",
            "STATUS:CONFIRMED\nDTSTART:20261120T090000Z",
            "2026-11-20T09:00:00Z",
        ),
        ("new", "DTSTART:20270501T100000Z", "2027-05-01T10:00:00Z"),
    ] {
        let server = FakeServer::default();
        let other = resource("other", &event("a&bc", "STATUS:CANCELLED"));
        let exact = resource(name, &event("a&b", start));
        server.respond("REPORT", 207, multistatus(&(other + &exact)));
        assert_eq!(read(&server, "a&b"), Read::Timed(expected.parse().unwrap()));
        let [request] = &server.requests("REPORT")[..] else {
            panic!("expected exactly one collection query");
        };
        assert_eq!(request.url, "https://cal.test/events/");
        assert_eq!(request.header("Depth"), Some("1"));
        assert_eq!(request.header("Authorization"), None);
        let body = request.text();
        assert!(body.contains(r#"name="VEVENT""#));
        assert!(body.contains(r#"name="UID""#));
        assert!(body.contains(">a&amp;b<"));
        assert!(!body.contains("time-range") && !body.contains("expand"));
        for method in ["GET", "PUT", "DELETE"] {
            assert!(server.requests(method).is_empty());
        }
    }
}

#[test]
fn cancellation_does_not_depend_on_a_readable_start() {
    for start in ["", "DTSTART:invalid", START] {
        let ics = event("x", &format!("STATUS:CANCELLED\n{start}"));
        assert_eq!(
            report(&resource("a", &ics), "x"),
            Read::Cancelled,
            "{start}"
        );
    }
}

#[test]
fn unsupported_events_and_time_zone_rules_are_distinct() {
    for field in [
        "RRULE:FREQ=WEEKLY",
        "RDATE:20261124T090000Z",
        "RECURRENCE-ID:20261118T090000Z",
        "EXDATE:20261125T090000Z",
    ] {
        let ics = event("x", &format!("{START}\n{field}"));
        assert_eq!(
            report(&resource("a", &ics), "x"),
            Read::Unsupported,
            "{field}"
        );
    }
    assert_eq!(
        report(&resource("b", &fixture("allday.ics")), "day-1"),
        Read::Unsupported
    );
    let apple = resource("apple", &fixture("apple.ics"));
    assert_eq!(
        report(&apple, "6B3C1F4E-2D1A-4F7E-9C3B-1A2B3C4D5E6F"),
        Read::Timed("2026-11-20T09:00:00Z".parse().unwrap())
    );
    assert_eq!(report(&apple, "3F1E2D4C-ALARM"), Read::Absent);
}

#[test]
fn duplicate_masters_are_ambiguous_even_if_only_one_has_a_start() {
    let first = resource("a", &event("x", START));
    let second = resource("b", &event("x", "STATUS:CANCELLED"));
    assert_eq!(report(&(first + &second), "x"), Read::Ambiguous);
    let shared = event(
        "x",
        &format!("{START}\nEND:VEVENT\nBEGIN:VEVENT\nUID:x\nSTATUS:CANCELLED"),
    );
    assert_eq!(report(&resource("c", &shared), "x"), Read::Ambiguous);
}

#[test]
fn only_a_complete_negative_report_is_absence() {
    assert_eq!(report("", "x"), Read::Absent);
    assert_eq!(
        report(&resource("a", &event("xy", START)), "x"),
        Read::Absent
    );
    let server = FakeServer::default();
    server.fail("REPORT", "connection-timeout");
    assert_eq!(read(&server, "x"), Read::Unavailable);
    assert_eq!(read(&server, ""), Read::Unavailable);
    assert_eq!(server.requests("REPORT").len(), 1);
    let server = FakeServer::default();
    let mut invalid = multistatus(&resource("a", &event("x", START))).into_bytes();
    let i = invalid.windows(5).position(|s| s == b"UID:x").unwrap();
    invalid[i + 4] = 0xff;
    server.respond("REPORT", 207, invalid);
    assert_eq!(read(&server, "x"), Read::Unavailable);
    for (status, body) in [
        (404, multistatus("")),
        (200, multistatus("")),
        (207, "<bad".into()),
        (207, "<multistatus/>".into()),
        (207, multistatus("<error/>")),
        (207, multistatus("truncated")),
    ] {
        let server = FakeServer::default();
        server.respond("REPORT", status, body.as_bytes());
        assert_eq!(read(&server, "x"), Read::Unavailable, "{status} {body}");
    }
}

#[test]
fn one_incomplete_response_blocks_even_an_apparent_cancellation() {
    let good = resource("a", &event("x", "STATUS:CANCELLED"));
    let other = resource("b", &event("xy", START));
    for bad in [
        "<response><href>/events/b.ics</href><status>HTTP/1.1 404 Not Found</status></response>"
            .into(),
        other.replace("200 OK", "403 Forbidden"),
        other.replace("/events/b.ics", ""),
        other.replace("/events/", "/tasks/"),
        other.replace("/events/", "https://other.test/events/"),
        other.replace(
            "</propstat>",
            "</propstat><propstat><prop><C:calendar-data/></prop>\
             <status>HTTP/1.1 403 Forbidden</status></propstat>",
        ),
        other.replace("200 OK", "2000 OK"),
        other.replace("<status>HTTP/1.1 200 OK</status>", ""),
        other.replace("C:calendar-data", "calendar-data"),
        resource("b", ""),
        resource("b", "not a calendar"),
    ] {
        assert_eq!(report(&bad, "x"), Read::Unavailable, "{bad}");
        assert_eq!(
            report(&format!("{good}{bad}"), "x"),
            Read::Unavailable,
            "{bad}"
        );
    }
}

#[test]
fn malformed_or_uncertain_event_never_supplies_a_start() {
    let valid = event("x", START);
    for bad in [
        valid.replace("END:VEVENT\n", ""),
        valid.replace("END:VCALENDAR\n", ""),
        valid.replace("UID:x\n", ""),
        valid.replace("UID:x", "UID:other\nUID:x"),
        format!("{valid}{valid}"),
        event("x", "SUMMARY:no start"),
        event("x", "DTSTART:invalid"),
        event("x", "DTSTART:20261120T100000"),
        event("x", "DTSTART;TZID=Unknown/Zone:20261120T100000"),
        event("x", &format!("{START}\n{START}")),
        event("x", &format!("{START}\nSTATUS:unknown")),
        event("x", &format!("{START}\nSTATUS:CONFIRMED\nSTATUS:CANCELLED")),
    ] {
        assert_eq!(
            report(&resource("a", &bad), "x"),
            Read::Unavailable,
            "{bad}"
        );
    }
}
