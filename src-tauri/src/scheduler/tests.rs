use super::cron;
use super::model::{Schedule, ScheduleKind};
use super::timing::{due, next_after, preview, resolve};
use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;

fn ms(tz: &str, local: &str) -> u64 {
    let tz: Tz = tz.parse().unwrap();
    let naive = NaiveDateTime::parse_from_str(local, "%Y-%m-%d %H:%M").unwrap();
    tz.from_local_datetime(&naive)
        .earliest()
        .unwrap()
        .timestamp_millis() as u64
}

fn schedule(kind: ScheduleKind, timezone: &str, start_date: &str, time: Option<&str>) -> Schedule {
    let mut schedule = Schedule {
        kind,
        timezone: timezone.into(),
        start_date: start_date.into(),
        start_at: 0,
        time_of_day: time.map(String::from),
        weekdays: Vec::new(),
        cron: None,
    };
    resolve(&mut schedule).unwrap();
    schedule
}

fn resolve_custom(expr: &str) -> Result<(), String> {
    let mut schedule = Schedule {
        kind: ScheduleKind::Custom,
        timezone: "Asia/Seoul".into(),
        start_date: "2026-12-02".into(),
        start_at: 0,
        time_of_day: None,
        weekdays: Vec::new(),
        cron: Some(expr.into()),
    };
    resolve(&mut schedule)
}

const SEOUL: &str = "Asia/Seoul";
const NEW_YORK: &str = "America/New_York";

#[test]
fn cron_parses_lists_ranges_steps() {
    let c = cron::parse("0,30 9-17/2 * * 1-5").unwrap();
    assert_eq!(
        c.times(),
        vec![
            (9, 0),
            (9, 30),
            (11, 0),
            (11, 30),
            (13, 0),
            (13, 30),
            (15, 0),
            (15, 30),
            (17, 0),
            (17, 30)
        ]
    );
    assert!(cron::parse("* * * *").is_err());
    assert!(cron::parse("MON * * * *").is_err());
    assert!(cron::parse("60 * * * *").is_err());
    assert!(cron::parse("* * * * 7").is_err());
    assert!(cron::parse("*/0 * * * *").is_err());
    assert!(cron::parse("5-1 * * * *").is_err());
}

#[test]
fn cron_day_and_weekday_are_ored_when_both_set() {
    let c = cron::parse("0 9 1 * 1").unwrap();
    let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert!(c.matches_date(date(2026, 6, 1)));
    assert!(c.matches_date(date(2026, 6, 8)));
    assert!(!c.matches_date(date(2026, 6, 2)));
    let only_day = cron::parse("0 9 1 * *").unwrap();
    assert!(!only_day.matches_date(date(2026, 6, 8)));
    let only_weekday = cron::parse("0 9 * * 1").unwrap();
    assert!(!only_weekday.matches_date(date(2026, 6, 1) + chrono::Days::new(1)));
    assert!(only_weekday.matches_date(date(2026, 6, 8)));
}

#[test]
fn cron_rejects_interval_under_15_minutes() {
    assert!(resolve_custom("*/10 * * * *").is_err());
    assert!(resolve_custom("0,10 9 * * *").is_err());
    assert!(resolve_custom("*/15 * * * *").is_ok());
}

#[test]
fn daily_next_is_today_or_tomorrow() {
    let s = schedule(ScheduleKind::Daily, SEOUL, "2026-12-01", Some("07:00"));
    assert_eq!(
        next_after(&s, ms(SEOUL, "2026-12-02 06:59")),
        Some(ms(SEOUL, "2026-12-02 07:00"))
    );
    assert_eq!(
        next_after(&s, ms(SEOUL, "2026-12-02 07:00")),
        Some(ms(SEOUL, "2026-12-03 07:00"))
    );
}

#[test]
fn weekdays_skip_weekend() {
    let s = schedule(ScheduleKind::Weekdays, SEOUL, "2026-12-01", Some("07:00"));
    assert_eq!(
        next_after(&s, ms(SEOUL, "2026-12-04 07:00")),
        Some(ms(SEOUL, "2026-12-07 07:00"))
    );
}

#[test]
fn weekly_uses_selected_days() {
    let mut s = Schedule {
        kind: ScheduleKind::Weekly,
        timezone: SEOUL.into(),
        start_date: "2026-12-01".into(),
        start_at: 0,
        time_of_day: Some("07:00".into()),
        weekdays: vec![0, 3],
        cron: None,
    };
    resolve(&mut s).unwrap();
    let first = next_after(&s, ms(SEOUL, "2026-12-02 07:00")).unwrap();
    assert_eq!(first, ms(SEOUL, "2026-12-06 07:00"));
    assert_eq!(next_after(&s, first), Some(ms(SEOUL, "2026-12-09 07:00")));
}

#[test]
fn once_fires_only_at_start() {
    let s = schedule(ScheduleKind::Once, SEOUL, "2026-12-05", Some("09:30"));
    assert_eq!(s.start_at, ms(SEOUL, "2026-12-05 09:30"));
    assert_eq!(next_after(&s, s.start_at - 1), Some(s.start_at));
    assert_eq!(next_after(&s, s.start_at), None);
}

#[test]
fn start_date_bounds_repeating() {
    let s = schedule(ScheduleKind::Daily, SEOUL, "2026-12-10", Some("07:00"));
    assert_eq!(s.start_at, ms(SEOUL, "2026-12-10 00:00"));
    assert_eq!(
        next_after(&s, ms(SEOUL, "2026-12-02 00:00")),
        Some(ms(SEOUL, "2026-12-10 07:00"))
    );
    assert_eq!(next_after(&s, 0), Some(ms(SEOUL, "2026-12-10 07:00")));
}

#[test]
fn dst_gap_shifts_forward() {
    let s = schedule(ScheduleKind::Daily, NEW_YORK, "2026-03-01", Some("02:30"));
    assert_eq!(
        next_after(&s, ms(NEW_YORK, "2026-03-07 03:00")),
        Some(ms(NEW_YORK, "2026-03-08 03:00"))
    );
}

#[test]
fn dst_overlap_runs_once() {
    let s = schedule(ScheduleKind::Daily, NEW_YORK, "2026-10-01", Some("01:30"));
    let first = next_after(&s, ms(NEW_YORK, "2026-11-01 00:00")).unwrap();
    assert_eq!(first, 1_793_511_000_000);
    assert_eq!(first, ms(NEW_YORK, "2026-11-01 01:30"));
    assert_eq!(
        next_after(&s, first),
        Some(ms(NEW_YORK, "2026-11-02 01:30"))
    );
}

#[test]
fn due_counts_missed_and_returns_latest() {
    let s = schedule(ScheduleKind::Daily, SEOUL, "2026-11-01", Some("07:00"));
    assert_eq!(
        due(
            &s,
            ms(SEOUL, "2026-12-01 07:00"),
            ms(SEOUL, "2026-12-04 08:00")
        ),
        (3, Some(ms(SEOUL, "2026-12-04 07:00")))
    );
    assert_eq!(
        due(
            &s,
            ms(SEOUL, "2026-12-04 07:00"),
            ms(SEOUL, "2026-12-04 08:00")
        ),
        (0, None)
    );
}

#[test]
fn preview_lists_upcoming_runs() {
    let s = schedule(ScheduleKind::Daily, SEOUL, "2026-12-01", Some("07:00"));
    assert_eq!(
        preview(&s, ms(SEOUL, "2026-12-02 08:00"), 2),
        vec![ms(SEOUL, "2026-12-03 07:00"), ms(SEOUL, "2026-12-04 07:00")]
    );
}

#[test]
fn resolve_rejects_invalid_input() {
    let base = |kind| Schedule {
        kind,
        timezone: SEOUL.into(),
        start_date: "2026-12-02".into(),
        start_at: 0,
        time_of_day: Some("07:00".into()),
        weekdays: vec![1],
        cron: None,
    };
    let mut s = base(ScheduleKind::Daily);
    s.timezone = "Mars/Base".into();
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Daily);
    s.time_of_day = Some("25:00".into());
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Daily);
    s.time_of_day = None;
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Daily);
    s.start_date = "2026-13-01".into();
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Weekly);
    s.weekdays = Vec::new();
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Weekly);
    s.weekdays = vec![7];
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Custom);
    assert!(resolve(&mut s).is_err());
    let mut s = base(ScheduleKind::Once);
    s.start_date = "2020-01-01".into();
    assert!(resolve(&mut s).is_ok());
    let mut s = base(ScheduleKind::Weekly);
    assert!(resolve(&mut s).is_ok());
}

#[test]
fn resolve_rejects_cron_without_occurrence_in_a_year() {
    assert!(resolve_custom("0 0 30 2 *").is_err());
    assert!(resolve_custom("0 0 31 4 *").is_err());
    assert!(resolve_custom("*/10 * 29 2 *").is_err());
}

#[test]
fn resolve_rejects_signed_time_of_day() {
    for text in ["+7:30", "07:+5", "-1:00"] {
        let mut s = Schedule {
            kind: ScheduleKind::Daily,
            timezone: SEOUL.into(),
            start_date: "2026-12-02".into(),
            start_at: 0,
            time_of_day: Some(text.into()),
            weekdays: Vec::new(),
            cron: None,
        };
        assert!(resolve(&mut s).is_err(), "{text}");
    }
}
