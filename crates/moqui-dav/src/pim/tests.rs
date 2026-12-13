/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The ICalendar tool over exports of Google, Apple and Outlook (testdata/); vCard's tests are `moqui_lib::pim`'s.

use indexmap::IndexMap;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use moqui_lib::object::{to_plain_string, Value};

use super::ics;

fn sample(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/pim/testdata")
            .join(name),
    )
    .unwrap()
}

fn text(map: &moqui_lib::object::ValueMap, key: &str) -> String {
    map.get(key).map(to_plain_string).unwrap_or_default()
}

fn local(millis: &Value, zone: &str) -> String {
    let Value::I64(millis) = millis else {
        panic!("{millis:?}")
    };
    Timestamp::from_millisecond(*millis)
        .unwrap()
        .to_zoned_datetime(TimeZone::get(zone).unwrap())
        .strftime("%Y-%m-%d %H:%M %:z")
        .to_string()
}

#[test]
fn a_google_calendar_reads_with_its_series_override_and_all_day_event() {
    let parsed = ics::parse(&sample("google.ics"), 2026);
    assert_eq!(text(&parsed, "calendarName"), "Team Calendar");
    assert_eq!(text(&parsed, "timeZone"), "America/Chicago");
    assert_eq!(text(&parsed, "method"), "PUBLISH");
    let Value::List(events) = &parsed["events"] else {
        panic!()
    };
    assert_eq!(events.len(), 3);
    let Value::Map(series) = &events[0] else { panic!() };
    assert_eq!(text(series, "uid"), "7kukuqrfedlm2f9t6sbe0a3eh8@google.com");
    assert_eq!(series["sequence"], Value::I64(2));
    assert_eq!(text(series, "summary"), "Team sync");
    assert_eq!(text(series, "description"), "Weekly sync, agenda:\n1. Status\n2. Risks");
    assert_eq!(text(series, "location"), "Room 4; Building B");
    assert_eq!(text(series, "status"), "CONFIRMED");
    assert_eq!(local(&series["start"], "America/Chicago"), "2026-10-19 10:00 -05:00");
    assert_eq!(local(&series["end"], "America/Chicago"), "2026-10-19 10:30 -05:00");
    assert_eq!(series["allDay"], Value::Bool(false));
    assert_eq!(text(series, "timeZone"), "America/Chicago");
    assert_eq!(text(series, "rrule"), "FREQ=WEEKLY;BYDAY=MO;UNTIL=20261207T155959Z");
    assert_eq!(series["exdates"], Value::List(vec![Value::string("20261102T100000")]));
    let Value::Map(organizer) = &series["organizer"] else {
        panic!()
    };
    assert_eq!(text(organizer, "name"), "Ada Lovelace");
    assert_eq!(text(organizer, "email"), "ada@example.com");
    let Value::List(attendees) = &series["attendees"] else {
        panic!()
    };
    let Value::Map(bob) = &attendees[1] else { panic!() };
    assert_eq!(text(bob, "partstat"), "NEEDS-ACTION");
    assert_eq!(text(bob, "role"), "OPT-PARTICIPANT");
    assert_eq!(bob["rsvp"], Value::Bool(true));
    let Value::List(alarms) = &series["alarms"] else {
        panic!()
    };
    let Value::Map(alarm) = &alarms[0] else { panic!() };
    assert_eq!(alarm["offsetMinutes"], Value::I64(10));
    assert_eq!(text(alarm, "action"), "DISPLAY");
    assert_eq!(local(&series["lastModified"], "UTC"), "2026-10-15 08:00 +00:00");

    let Value::Map(moved) = &events[1] else { panic!() };
    assert_eq!(
        local(&moved["recurrenceId"], "America/Chicago"),
        "2026-10-26 10:00 -05:00"
    );
    assert_eq!(local(&moved["start"], "America/Chicago"), "2026-10-26 14:00 -05:00");

    let Value::Map(holiday) = &events[2] else { panic!() };
    assert_eq!(holiday["allDay"], Value::Bool(true));
    assert_eq!(holiday["start"], Value::Null);
    assert_eq!(text(holiday, "startDate"), "2026-11-26");
    assert_eq!(text(holiday, "endDate"), "2026-11-28");

    // the series expands with its EXDATE across the change to standard time, to its UNTIL
    let zone = TimeZone::get("America/Chicago").unwrap();
    let Value::I64(start) = series["start"] else { panic!() };
    let starts = super::rrule::expand_set(
        Some(&text(series, "rrule")),
        Timestamp::from_millisecond(start).unwrap(),
        &zone,
        &["20261102T100000".to_string()],
        &[],
        None,
        None,
        &|name| TimeZone::get(name).ok(),
    )
    .unwrap();
    let starts: Vec<String> = starts
        .iter()
        .map(|at| local(&Value::I64(at.as_millisecond()), "America/Chicago"))
        .collect();
    assert_eq!(
        starts,
        [
            "2026-10-19 10:00 -05:00",
            "2026-10-26 10:00 -05:00",
            "2026-11-09 10:00 -06:00",
            "2026-11-16 10:00 -06:00",
            "2026-11-23 10:00 -06:00",
            // UNTIL is 09:59:59 that Monday, before its instance
            "2026-11-30 10:00 -06:00"
        ]
    );
}

#[test]
fn an_outlook_request_with_a_windows_zone() {
    let parsed = ics::parse(&sample("outlook.ics"), 2026);
    assert_eq!(text(&parsed, "method"), "REQUEST");
    let Value::List(events) = &parsed["events"] else {
        panic!()
    };
    let Value::Map(event) = &events[0] else { panic!() };
    assert_eq!(text(event, "timeZone"), "America/Los_Angeles");
    assert_eq!(local(&event["start"], "America/Los_Angeles"), "2026-10-08 09:00 -07:00");
    assert_eq!(text(event, "summary"), "Planning");
    let Value::List(attendees) = &event["attendees"] else {
        panic!()
    };
    let Value::Map(room) = &attendees[1] else { panic!() };
    assert_eq!(text(room, "cutype"), "RESOURCE");
    let Value::List(alarms) = &event["alarms"] else {
        panic!()
    };
    let Value::Map(alarm) = &alarms[0] else { panic!() };
    assert_eq!(alarm["offsetMinutes"], Value::I64(15));
    // the second Thursday of six months, across the change to standard time
    let zone = TimeZone::get("America/Los_Angeles").unwrap();
    let Value::I64(start) = event["start"] else { panic!() };
    let rule = super::rrule::Rule::parse(&text(event, "rrule")).unwrap();
    let starts: Vec<String> = super::rrule::expand(
        &rule,
        Timestamp::from_millisecond(start).unwrap(),
        &zone,
        None,
        None,
        100,
    )
    .iter()
    .map(|at| local(&Value::I64(at.as_millisecond()), "America/Los_Angeles"))
    .collect();
    assert_eq!(
        starts,
        [
            "2026-10-08 09:00 -07:00",
            "2026-11-12 09:00 -08:00",
            "2026-12-10 09:00 -08:00",
            "2027-01-14 09:00 -08:00",
            "2027-02-11 09:00 -08:00",
            "2027-03-11 09:00 -08:00"
        ]
    );
}

#[test]
fn an_apple_calendar_with_a_vtimezone_of_its_own_floating_times_and_alarms() {
    let parsed = ics::parse(&sample("apple.ics"), 2026);
    assert_eq!(text(&parsed, "calendarName"), "Privat");
    let Value::List(events) = &parsed["events"] else {
        panic!()
    };
    let Value::Map(concert) = &events[0] else { panic!() };
    let zone = text(concert, "timeZone");
    assert!(zone.starts_with("Europe/"), "{zone}");
    assert_eq!(local(&concert["start"], "Europe/Berlin"), "2026-10-24 18:30 +02:00");
    assert_eq!(local(&concert["end"], "Europe/Berlin"), "2026-10-24 20:30 +02:00");
    let Value::List(alarms) = &concert["alarms"] else {
        panic!()
    };
    let Value::Map(first) = &alarms[0] else { panic!() };
    assert_eq!(first["offsetMinutes"], Value::I64(30));
    let Value::Map(second) = &alarms[1] else { panic!() };
    assert_eq!(second["offsetMinutes"], Value::I64(-120));
    assert_eq!(text(second, "action"), "EMAIL");
    let Value::Map(birthday) = &events[1] else { panic!() };
    assert_eq!(text(birthday, "startDate"), "2026-06-15");
    assert_eq!(text(birthday, "endDate"), "2026-06-16");
    assert_eq!(text(birthday, "rrule"), "FREQ=YEARLY");
    // a floating time without X-WR-TIMEZONE is UTC
    let Value::Map(floating) = &events[2] else { panic!() };
    assert_eq!(local(&floating["start"], "UTC"), "2026-11-01 09:00 +00:00");
}

#[test]
fn calendars_write_with_vtimezones_and_read_back() {
    let parsed = ics::parse(&sample("google.ics"), 2026);
    let mut calendar = IndexMap::default();
    calendar.insert("method".to_string(), Value::string("PUBLISH"));
    calendar.insert("calendarName".to_string(), Value::string("Team, Calendar"));
    calendar.insert("timeZone".to_string(), Value::string("America/Chicago"));
    calendar.insert("events".to_string(), parsed["events"].clone());
    let now = Timestamp::from_millisecond(1_792_400_000_000).unwrap();
    let written = ics::write(&calendar, now).unwrap();
    assert!(
        written.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Moqui Framework//mr-moqui//EN\r\n"),
        "{written}"
    );
    assert!(written.split("\r\n").all(|line| line.len() <= 75), "{written}");
    let unfolded = super::line::unfold(&written);
    for line in [
        "METHOD:PUBLISH",
        "X-WR-CALNAME:Team\\, Calendar",
        "BEGIN:VTIMEZONE",
        "TZID:America/Chicago",
        "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU",
        "DTSTART;TZID=America/Chicago:20261019T100000",
        "RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20261207T155959Z",
        "EXDATE;TZID=America/Chicago:20261102T100000",
        "RECURRENCE-ID;TZID=America/Chicago:20261026T100000",
        "DTSTART;VALUE=DATE:20261126",
        "DTEND;VALUE=DATE:20261128",
        "ORGANIZER;CN=Ada Lovelace:mailto:ada@example.com",
        "ATTENDEE;CN=bob@example.com;CUTYPE=INDIVIDUAL;ROLE=OPT-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:bob@example.com",
        "TRIGGER:-PT10M",
        "LOCATION:Room 4\\; Building B",
        "SEQUENCE:2",
    ] {
        assert!(unfolded.iter().any(|have| have == line), "{line} in\n{written}");
    }
    let again = ics::parse(&written, 2026);
    let (Value::List(before), Value::List(after)) = (&parsed["events"], &again["events"]) else {
        panic!()
    };
    for (one, two) in before.iter().zip(after) {
        let (Value::Map(one), Value::Map(two)) = (one, two) else {
            panic!()
        };
        for key in [
            "uid",
            "start",
            "end",
            "startDate",
            "endDate",
            "rrule",
            "exdates",
            "recurrenceId",
            "summary",
            "timeZone",
        ] {
            assert_eq!(one[key], two[key], "{key}");
        }
    }
    // iMIP: a CANCEL is cancelled and carries no alarms; a UTC event has no VTIMEZONE
    let mut cancel = calendar.clone();
    cancel.insert("method".to_string(), Value::string("CANCEL"));
    cancel.shift_remove("timeZone");
    let Value::List(events) = &calendar["events"] else {
        panic!()
    };
    let Value::Map(mut first) = events[0].clone() else {
        panic!()
    };
    first.insert("timeZone".to_string(), Value::Null);
    cancel.insert("events".to_string(), Value::List(vec![Value::Map(first)]));
    let cancelled = ics::write(&cancel, now).unwrap();
    assert!(
        cancelled.contains("\r\nSTATUS:CANCELLED\r\n")
            && !cancelled.contains("VALARM")
            && !cancelled.contains("VTIMEZONE"),
        "{cancelled}"
    );
    assert!(cancelled.contains("\r\nDTSTART:20261019T150000Z\r\n"), "{cancelled}");
    // a REPLY for one attendee carries that attendee only
    let mut reply = cancel.clone();
    reply.insert("method".to_string(), Value::string("REPLY"));
    reply.insert("attendee".to_string(), Value::string("BOB@example.com"));
    let replied = super::line::unfold(&ics::write(&reply, now).unwrap()).join("\n");
    assert!(
        replied.contains("METHOD:REPLY")
            && replied.contains("mailto:bob@example.com")
            && !replied.contains("ATTENDEE;CN=Ada"),
        "{replied}"
    );
}

#[test]
fn durations_read() {
    assert_eq!(ics::parse_duration("-PT15M"), Some(-900));
    assert_eq!(ics::parse_duration("P1DT2H"), Some(93_600));
    assert_eq!(ics::parse_duration("P2W"), Some(1_209_600));
    assert_eq!(ics::parse_duration("-P0DT0H10M0S"), Some(-600));
    assert_eq!(ics::parse_duration("PT"), None);
    assert_eq!(ics::parse_duration("15M"), None);
}

#[test]
fn a_this_and_future_override_keeps_its_range() {
    let source = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:weekly-1\r\n\
        DTSTART;TZID=America/Chicago:20261005T090000\r\nDTEND;TZID=America/Chicago:20261005T093000\r\n\
        RRULE:FREQ=WEEKLY;COUNT=6\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:weekly-1\r\n\
        RECURRENCE-ID;RANGE=thisandfuture;TZID=America/Chicago:20261019T090000\r\n\
        DTSTART;TZID=America/Chicago:20261019T110000\r\nDTEND;TZID=America/Chicago:20261019T113000\r\n\
        SUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:weekly-1\r\n\
        RECURRENCE-ID;TZID=America/Chicago:20261012T090000\r\nDTSTART;TZID=America/Chicago:20261012T100000\r\n\
        SUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = ics::parse(source, 2026);
    let Value::List(events) = &parsed["events"] else {
        panic!()
    };
    let event = |index: usize| {
        let Value::Map(event) = &events[index] else { panic!() };
        event.clone()
    };
    assert_eq!(event(0)["recurrenceRange"], Value::Null);
    assert_eq!(text(&event(1), "recurrenceRange"), "THISANDFUTURE");
    assert_eq!(
        local(&event(1)["recurrenceId"], "America/Chicago"),
        "2026-10-19 09:00 -05:00"
    );
    assert_eq!(event(2)["recurrenceRange"], Value::Null);

    let mut calendar = IndexMap::default();
    calendar.insert("events".to_string(), parsed["events"].clone());
    let written = ics::write(&calendar, Timestamp::from_millisecond(1_792_400_000_000).unwrap()).unwrap();
    let unfolded = super::line::unfold(&written);
    assert!(
        unfolded
            .iter()
            .any(|line| line == "RECURRENCE-ID;RANGE=THISANDFUTURE;TZID=America/Chicago:20261019T090000"),
        "{written}"
    );
    assert!(
        unfolded
            .iter()
            .any(|line| line == "RECURRENCE-ID;TZID=America/Chicago:20261012T090000"),
        "{written}"
    );
    let again = ics::parse(&written, 2026);
    let (Value::List(before), Value::List(after)) = (&parsed["events"], &again["events"]) else {
        panic!()
    };
    assert_eq!(before.len(), after.len());
    for (one, two) in before.iter().zip(after) {
        let (Value::Map(one), Value::Map(two)) = (one, two) else {
            panic!()
        };
        for key in ["uid", "start", "recurrenceId", "recurrenceRange"] {
            assert_eq!(one[key], two[key], "{key}");
        }
    }
}

#[test]
fn to_dos_read_and_write_and_a_calendar_object_has_no_method() {
    let source = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:todo-1\r\nSUMMARY:File the report\r\n\
        DUE;VALUE=DATE:20261030\r\nSTATUS:IN-PROCESS\r\nPERCENT-COMPLETE:40\r\nPRIORITY:1\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:todo-2\r\nSUMMARY:Call back\r\nDUE:20261021T150000Z\r\nSTATUS:COMPLETED\r\n\
        COMPLETED:20261021T140000Z\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let parsed = ics::parse(source, 2026);
    let Some(Value::List(todos)) = parsed.get("todos") else {
        panic!("{parsed:?}")
    };
    assert_eq!(todos.len(), 2);
    let (Value::Map(first), Value::Map(second)) = (&todos[0], &todos[1]) else {
        panic!()
    };
    assert_eq!(text(first, "dueDate"), "2026-10-30");
    assert_eq!(text(first, "status"), "IN-PROCESS");
    assert_eq!(text(first, "percentComplete"), "40");
    assert_eq!(text(second, "due"), "1792594800000");
    assert_eq!(text(second, "completed"), "1792591200000");
    let mut calendar = IndexMap::default();
    calendar.insert("calendarObject".to_string(), Value::Bool(true));
    calendar.insert("todos".to_string(), Value::List(todos.clone()));
    let written = ics::write(&calendar, Timestamp::from_millisecond(1_792_000_000_000).unwrap()).unwrap();
    assert!(!written.contains("METHOD:"), "{written}");
    assert!(
        written.contains("DUE;VALUE=DATE:20261030") && written.contains("PERCENT-COMPLETE:40"),
        "{written}"
    );
    assert!(
        written.contains("COMPLETED:20261021T140000Z") && written.contains("STATUS:COMPLETED"),
        "{written}"
    );
    let again = ics::parse(&written, 2026);
    let Some(Value::List(back)) = again.get("todos") else {
        panic!()
    };
    assert_eq!(back, todos, "a to-do reads back as it was written");
}

/// SEC-FIL-82: a file of nested BEGIN lines with no END reads in a small stack (the drop of a deep tree recursed a
/// level for each, past any stack), and what it holds past the depth limit is left out: the event before it and the
/// calendar after it are read. The levels a real calendar uses (an alarm in an event) are kept.
#[test]
fn nested_components_past_the_depth_limit_are_left_out_in_a_small_stack() {
    let source = format!(
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:kept\r\nDTSTART:20261005T090000Z\r\nSUMMARY:Kept\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n{}END:VCALENDAR\r\n\
        BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:after\r\nDTSTART:20261006T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        "BEGIN:X\r\n".repeat(200_000)
    );
    let parsed = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || ics::parse(&source, 2026))
        .unwrap()
        .join()
        .expect("read in a 256 KiB stack");
    let Some(Value::List(events)) = parsed.get("events") else {
        panic!("{parsed:?}")
    };
    let uids: Vec<String> = events
        .iter()
        .map(|event| match event {
            Value::Map(event) => text(event, "uid"),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(uids, ["kept", "after"]);
    let Value::Map(kept) = &events[0] else { panic!() };
    assert!(
        matches!(kept.get("alarms"), Some(Value::List(alarms)) if alarms.len() == 1),
        "{kept:?}"
    );
}

/// SEC-FIL-82: a file holds at most `MAX_COMPONENTS` components; the rest of it is left out.
#[test]
fn a_calendar_file_holds_at_most_its_component_count() {
    let file = |empty: usize| {
        format!(
            "{}BEGIN:VEVENT\r\nUID:last\r\nDTSTART:20261005T090000Z\r\nEND:VEVENT\r\n",
            "BEGIN:X\r\nEND:X\r\n".repeat(empty)
        )
    };
    let events = |text: &str| match ics::parse(text, 2026).get("events") {
        Some(Value::List(events)) => events.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        events(&file(ics::MAX_COMPONENTS - 1)),
        1,
        "the last of the limit is read"
    );
    assert_eq!(events(&file(ics::MAX_COMPONENTS)), 0, "one past it is not");
}

/// An all-day event's DURATION past jiff's range of days, or past the seconds of an i64, gives no end date and is
/// not a panic (SEC-FIL-93); a VTIMEZONE's rule with a malformed BYDAY is read as no rule.
#[test]
fn a_malformed_duration_or_zone_rule_is_not_a_panic() {
    for duration in ["P99999999D", "P99999999999999999W"] {
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:long\r\nDTSTART;VALUE=DATE:20261019\r\nDURATION:{duration}\r\nSUMMARY:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let parsed = ics::parse(&text, 2026);
        let Value::List(events) = &parsed["events"] else {
            panic!("{parsed:?}")
        };
        assert_eq!(events.len(), 1, "{duration}");
    }
    let zone = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:Odd\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=€\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:z\r\nDTSTART;TZID=Odd:20261019T100000\r\nSUMMARY:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = ics::parse(zone, 2026);
    let Value::List(events) = &parsed["events"] else {
        panic!("{parsed:?}")
    };
    assert_eq!(events.len(), 1);
}
