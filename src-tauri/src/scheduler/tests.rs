use super::cron;
use super::engine::{Finished, Gate, GateOutcome, ManagedView};
use super::model::{
    Agent, Book, Execution, ExecutionStatus, MissedRunPolicy, OverlapPolicy, Schedule,
    ScheduleInput, ScheduleKind, ScheduledTask, Trigger, validate_input,
};
use super::store;
use super::timing::{due, next_after, preview, resolve};
use crate::context::AgentProvider;
use crate::orchestration::TaskStatus;
use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use std::collections::HashMap;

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

fn input(prompt: &str) -> ScheduleInput {
    ScheduleInput {
        title: None,
        prompt: prompt.into(),
        repository_id: "repo".into(),
        agent: Agent::Auto,
        schedule: schedule(
            ScheduleKind::Daily,
            "Asia/Seoul",
            "2026-12-02",
            Some("09:00"),
        ),
        missed_run_policy: MissedRunPolicy::default(),
        overlap_policy: OverlapPolicy::default(),
        max_runtime_minutes: 60,
    }
}

#[test]
fn input_accepts_secret_but_rejects_oversized_prompt() {
    assert!(validate_input(&mut input("deploy with token=abcdef123456")).is_ok());
    assert!(validate_input(&mut input(&"a".repeat(12_001))).is_err());
    assert!(validate_input(&mut input("   \n ")).is_err());
    assert!(validate_input(&mut input("bad\0prompt")).is_err());
    assert!(validate_input(&mut input(&"a".repeat(12_000))).is_ok());
}

#[test]
fn input_defaults_title_from_prompt_and_limits_runtime() {
    let mut value = input("  테스트를 실행한다\n자세한 설명");
    validate_input(&mut value).unwrap();
    assert_eq!(value.title.as_deref(), Some("테스트를 실행한다"));
    let mut value = input("run");
    value.title = Some("x".repeat(81));
    assert!(validate_input(&mut value).is_err());
    for minutes in [4, 721] {
        let mut value = input("run");
        value.max_runtime_minutes = minutes;
        assert!(validate_input(&mut value).is_err());
    }
}

#[test]
fn serde_uses_spec_wire_names() {
    assert_eq!(serde_json::to_value(Agent::Auto).unwrap(), "auto");
    assert_eq!(
        serde_json::to_value(MissedRunPolicy::RunOnStartup).unwrap(),
        "run-on-startup"
    );
    assert_eq!(
        serde_json::to_value(ExecutionStatus::AwaitingConfirmation).unwrap(),
        "awaiting_confirmation"
    );
    assert_eq!(serde_json::to_value(Trigger::Missed).unwrap(), "missed");
    assert_eq!(serde_json::to_value(OverlapPolicy::Queue).unwrap(), "queue");
    let task = ScheduledTask {
        id: "a".into(),
        title: "t".into(),
        prompt: "p".into(),
        repository_id: "r".into(),
        worktree_path: "/tmp".into(),
        agent: Agent::Claude,
        schedule: schedule(
            ScheduleKind::Daily,
            "Asia/Seoul",
            "2026-12-02",
            Some("09:00"),
        ),
        enabled: true,
        missed_run_policy: MissedRunPolicy::Confirm,
        overlap_policy: OverlapPolicy::Skip,
        max_runtime_minutes: 60,
        next_run_at: Some(1),
        last_run_at: None,
        last_scheduled_at: None,
        missed_count: 0,
        created_at: 1,
        updated_at: 1,
    };
    let value = serde_json::to_value(task).unwrap();
    assert!(value.get("nextRunAt").is_some());
    assert!(value.get("missedRunPolicy").is_some());
    assert!(ExecutionStatus::Running.is_open() && ExecutionStatus::AwaitingUser.is_open());
    assert!(ExecutionStatus::Failed.is_final() && !ExecutionStatus::Pending.is_final());
    assert_eq!(Agent::Auto.provider(), None);
}

#[test]
fn store_round_trips_and_missing_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested");
    let book = store::open(&path).unwrap();
    assert!(book.schedules.is_empty() && book.executions.is_empty());
    let book = Book {
        schedules: Vec::new(),
        executions: vec![Execution {
            id: "e".into(),
            scheduled_task_id: "s".into(),
            managed_task_id: None,
            repository_id: "r".into(),
            scheduled_at: 5,
            started_at: None,
            completed_at: None,
            status: ExecutionStatus::Pending,
            trigger: Trigger::Manual,
            providers: vec![crate::context::AgentProvider::Claude],
            changed_files: Vec::new(),
            base_head: None,
            waiting_since: None,
            task_removed: false,
            limit_waived: true,
            error: None,
            outcome_recorded: false,
        }],
    };
    store::save(&path, &book).unwrap();
    let loaded = store::open(&path).unwrap();
    assert_eq!(
        serde_json::to_value(&loaded).unwrap(),
        serde_json::to_value(&book).unwrap()
    );
    assert!(loaded.executions[0].limit_waived);
    let mut legacy = serde_json::to_value(&book).unwrap();
    assert_eq!(legacy["executions"][0]["limitWaived"], true);
    legacy["executions"][0]
        .as_object_mut()
        .unwrap()
        .remove("limitWaived");
    let legacy: Book = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.executions[0].limit_waived);
}

#[test]
fn input_defaults_runtime_to_120_minutes() {
    let mut value = serde_json::to_value(input("run")).unwrap();
    value.as_object_mut().unwrap().remove("maxRuntimeMinutes");
    let parsed: ScheduleInput = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.max_runtime_minutes, 120);
}

const REPO: &str = "repo";

fn daily(start_date: &str, time: &str) -> ScheduleInput {
    let mut value = input("야간 점검을 실행한다");
    value.schedule = schedule(ScheduleKind::Daily, SEOUL, start_date, Some(time));
    value
}

fn seoul(local: &str) -> u64 {
    ms(SEOUL, local)
}

fn created(value: ScheduleInput, now: u64) -> (Book, String) {
    let mut book = Book::default();
    let task = book.create(value, "/tmp/repo".into(), now).unwrap();
    (book, task.id)
}

fn view(status: TaskStatus) -> ManagedView {
    ManagedView {
        status,
        providers: Vec::new(),
    }
}

fn history(book: &Book, id: &str) -> Vec<(ExecutionStatus, Trigger)> {
    let mut list = book.executions(id).unwrap();
    list.reverse();
    list.iter().map(|e| (e.status, e.trigger)).collect()
}

fn find(book: &Book, execution: &str) -> Execution {
    book.executions
        .iter()
        .find(|e| e.id == execution)
        .cloned()
        .unwrap()
}

fn latest_id(book: &Book, id: &str) -> String {
    book.executions(id).unwrap()[0].id.clone()
}

fn run_once(book: &mut Book, id: &str, managed: &str, at: u64) -> String {
    let execution = book.enqueue_manual(id, at).unwrap();
    book.started(&execution, managed.into(), Some("abc".into()), at);
    assert!(
        book.observe(managed, view(TaskStatus::Completed), at + 1)
            .is_some()
    );
    execution
}

#[test]
fn due_occurrence_creates_pending_and_advances_next() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    assert_eq!(
        book.schedules[0].next_run_at,
        Some(seoul("2026-12-02 07:00"))
    );
    assert!(
        book.collect_due(seoul("2026-12-02 06:59"))
            .notifications
            .is_empty()
    );
    assert!(book.executions.is_empty());
    let due = book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    assert!(due.notifications.is_empty());
    assert_eq!(
        history(&book, &id),
        vec![(ExecutionStatus::Pending, Trigger::Schedule)]
    );
    let execution = &book.executions[0];
    assert_eq!(execution.scheduled_at, seoul("2026-12-02 07:00"));
    assert_eq!(execution.repository_id, REPO);
    let task = &book.schedules[0];
    assert_eq!(task.last_scheduled_at, Some(seoul("2026-12-02 07:00")));
    assert_eq!(task.next_run_at, Some(seoul("2026-12-03 07:00")));
    assert_eq!(task.missed_count, 0);
    assert_eq!(book.ready(), vec![execution.id.clone()]);
    let list = book.list();
    assert_eq!(list.schedules.len(), 1);
    assert_eq!(list.latest[0].id, book.executions[0].id);
}

#[test]
fn restart_does_not_rerun_processed_occurrence() {
    let dir = tempfile::tempdir().unwrap();
    let now = seoul("2026-12-02 07:00") + 30_000;
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    book.collect_due(now);
    store::save(dir.path(), &book).unwrap();
    let mut book = store::open(dir.path()).unwrap();
    book.collect_due(now);
    book.collect_due(now + 60_000);
    assert_eq!(book.executions(&id).unwrap().len(), 1);
}

#[test]
fn clock_moved_back_does_not_rerun() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    book.collect_due(seoul("2026-12-02 06:50"));
    assert_eq!(book.executions(&id).unwrap().len(), 1);
    let task = &book.schedules[0];
    assert!(task.next_run_at.unwrap() > task.last_scheduled_at.unwrap());
    book.schedules[0].next_run_at = Some(seoul("2026-12-02 07:00"));
    book.collect_due(seoul("2026-12-02 07:01"));
    assert_eq!(book.executions(&id).unwrap().len(), 1);
    assert_eq!(
        book.schedules[0].next_run_at,
        Some(seoul("2026-12-03 07:00"))
    );
}

#[test]
fn editing_time_does_not_fire_past_occurrence() {
    let now = seoul("2026-12-02 06:30");
    let (mut book, id) = created(daily("2026-12-02", "07:00"), now);
    let task = book
        .update(&id, daily("2026-12-02", "06:00"), "/tmp/repo".into(), now)
        .unwrap();
    assert_eq!(task.next_run_at, Some(seoul("2026-12-03 06:00")));
    assert_eq!(task.schedule.time_of_day.as_deref(), Some("06:00"));
    book.collect_due(now + 60_000);
    assert!(book.executions.is_empty());
    book.collect_due(seoul("2026-12-03 06:00") + 30_000);
    assert_eq!(
        history(&book, &id),
        vec![(ExecutionStatus::Pending, Trigger::Schedule)]
    );
    assert_eq!(book.schedules[0].missed_count, 0);
}

#[test]
fn missed_runs_follow_policy_and_count() {
    let created_at = seoul("2026-12-01 06:00");
    let now = seoul("2026-12-03 08:00");
    let mut outcomes = Vec::new();
    for policy in [
        MissedRunPolicy::Skip,
        MissedRunPolicy::RunOnStartup,
        MissedRunPolicy::Confirm,
    ] {
        let mut value = daily("2026-12-01", "07:00");
        value.missed_run_policy = policy;
        let (mut book, id) = created(value, created_at);
        let due = book.collect_due(now);
        let task = &book.schedules[0];
        assert_eq!(task.missed_count, 3);
        assert_eq!(task.last_scheduled_at, Some(seoul("2026-12-03 07:00")));
        assert_eq!(task.next_run_at, Some(seoul("2026-12-04 07:00")));
        let list = book.executions(&id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].scheduled_at, seoul("2026-12-03 07:00"));
        outcomes.push((
            list[0].status,
            list[0].trigger,
            due.notifications,
            list[0].error.clone(),
        ));
    }
    assert_eq!(outcomes[0].0, ExecutionStatus::Skipped);
    assert_eq!(
        outcomes[0].3.as_deref(),
        Some("앱이 실행 중이 아니어서 건너뜀 (3회 누락)")
    );
    assert!(outcomes[0].2.is_empty());
    assert_eq!(
        (outcomes[1].0, outcomes[1].1),
        (ExecutionStatus::Pending, Trigger::Missed)
    );
    assert!(outcomes[1].2.is_empty());
    assert_eq!(outcomes[2].0, ExecutionStatus::AwaitingConfirmation);
    assert_eq!(outcomes[2].2.len(), 1);
    assert_eq!(outcomes[2].2[0].0, "예약 실행 확인 필요");
    assert!(outcomes[2].2[0].1.contains("야간 점검을 실행한다"));
}

#[test]
fn new_occurrence_supersedes_unanswered_confirmation() {
    let (mut book, id) = created(daily("2026-12-01", "07:00"), seoul("2026-12-01 06:00"));
    book.collect_due(seoul("2026-12-03 08:00"));
    let waiting = latest_id(&book, &id);
    assert!(book.ready().is_empty());
    let due = book.collect_due(seoul("2026-12-04 07:00") + 30_000);
    assert!(due.notifications.is_empty());
    assert_eq!(
        history(&book, &id),
        vec![
            (ExecutionStatus::Skipped, Trigger::Missed),
            (ExecutionStatus::Pending, Trigger::Schedule)
        ]
    );
    assert!(
        book.resolve_missed(&waiting, true, seoul("2026-12-04 07:02"))
            .is_err()
    );
    assert_eq!(book.schedules[0].missed_count, 3);

    let (mut book, id) = created(daily("2026-12-01", "07:00"), seoul("2026-12-01 06:00"));
    book.collect_due(seoul("2026-12-03 08:00"));
    let waiting = latest_id(&book, &id);
    book.resolve_missed(&waiting, false, seoul("2026-12-03 08:01"))
        .unwrap();
    assert_eq!(find(&book, &waiting).status, ExecutionStatus::Skipped);
    book.schedules[0].next_run_at = Some(seoul("2026-12-03 07:00"));
    book.schedules[0].last_scheduled_at = Some(seoul("2026-12-02 07:00"));
    book.collect_due(seoul("2026-12-03 08:02"));
    let again = latest_id(&book, &id);
    book.resolve_missed(&again, true, seoul("2026-12-03 08:03"))
        .unwrap();
    let resolved = find(&book, &again);
    assert_eq!(
        (resolved.status, resolved.trigger),
        (ExecutionStatus::Pending, Trigger::Missed)
    );
    assert_eq!(book.ready(), vec![again]);
}

#[test]
fn overlap_skip_and_queue() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    let first = latest_id(&book, &id);
    book.started(&first, "m1".into(), None, seoul("2026-12-02 07:01"));
    assert_eq!(book.running_count(), 1);
    assert!(book.ready().is_empty());
    let due = book.collect_due(seoul("2026-12-03 07:00") + 30_000);
    assert_eq!(due.notifications.len(), 1);
    assert_eq!(due.notifications[0].0, "이전 예약 실행 확인 필요");
    let skipped = find(&book, &latest_id(&book, &id));
    assert_eq!(skipped.status, ExecutionStatus::Skipped);
    assert_eq!(
        skipped.error.as_deref(),
        Some("이전 실행이 아직 끝나지 않음")
    );
    assert!(
        book.collect_due(seoul("2026-12-04 07:00") + 30_000)
            .notifications
            .is_empty()
    );
    assert_eq!(history(&book, &id).len(), 3);

    let mut value = daily("2026-12-02", "07:00");
    value.overlap_policy = OverlapPolicy::Queue;
    let (mut book, id) = created(value, seoul("2026-12-02 06:00"));
    book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    let first = latest_id(&book, &id);
    book.started(&first, "m1".into(), None, seoul("2026-12-02 07:01"));
    assert!(
        book.collect_due(seoul("2026-12-03 07:00") + 30_000)
            .notifications
            .is_empty()
    );
    let queued = latest_id(&book, &id);
    assert!(
        book.collect_due(seoul("2026-12-04 07:00") + 30_000)
            .notifications
            .is_empty()
    );
    assert_eq!(
        history(&book, &id)
            .into_iter()
            .map(|(status, _)| status)
            .collect::<Vec<_>>(),
        vec![
            ExecutionStatus::Running,
            ExecutionStatus::Pending,
            ExecutionStatus::Skipped
        ]
    );
    assert!(book.ready().is_empty());
    book.observe("m1", view(TaskStatus::Completed), seoul("2026-12-04 07:05"));
    assert_eq!(book.ready(), vec![queued]);
    assert_eq!(book.running_count(), 0);
}

#[test]
fn busy_gate_fails_after_30_minutes() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let start = seoul("2026-12-02 07:00");
    book.collect_due(start + 30_000);
    let execution = latest_id(&book, &id);
    let busy = || Gate::Busy("작업 트리 사용 중".into());
    assert_eq!(
        book.apply_gate(&execution, busy(), start),
        GateOutcome::Wait
    );
    assert_eq!(find(&book, &execution).waiting_since, Some(start));
    assert_eq!(book.wake_at(start + 10), Some(start + 10 + 300_000));
    assert_eq!(
        book.apply_gate(&execution, busy(), start + 1_800_000),
        GateOutcome::Wait
    );
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Pending);
    assert_eq!(
        book.apply_gate(&execution, busy(), start + 1_800_001),
        GateOutcome::Failed
    );
    let failed = find(&book, &execution);
    assert_eq!(failed.status, ExecutionStatus::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("실행 조건이 충족되지 않음: 작업 트리 사용 중")
    );

    let other = book.enqueue_manual(&id, start + 1_900_000).unwrap();
    assert_eq!(
        book.apply_gate(
            &other,
            Gate::Blocked("Agent 미인증".into()),
            start + 1_900_000
        ),
        GateOutcome::Failed
    );
    assert_eq!(find(&book, &other).error.as_deref(), Some("Agent 미인증"));
    let ready = book.enqueue_manual(&id, start + 2_000_000).unwrap();
    assert_eq!(
        book.apply_gate(&ready, Gate::Ready, start + 2_000_000),
        GateOutcome::Dispatch
    );
    assert_eq!(find(&book, &ready).status, ExecutionStatus::Pending);
}

#[test]
fn missing_repository_disables_schedule() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let now = seoul("2026-12-02 07:00") + 30_000;
    book.collect_due(now);
    let execution = latest_id(&book, &id);
    assert_eq!(
        book.apply_gate(&execution, Gate::RepositoryMissing, now),
        GateOutcome::Failed
    );
    let failed = find(&book, &execution);
    assert_eq!(failed.status, ExecutionStatus::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("등록된 저장소를 찾을 수 없어 예약을 비활성화했습니다.")
    );
    assert!(!book.schedules[0].enabled);
    assert_eq!(book.wake_at(now), None);
    book.collect_due(seoul("2026-12-03 07:00") + 30_000);
    assert_eq!(book.executions(&id).unwrap().len(), 1);
}

#[test]
fn observe_maps_status_and_freezes_final() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    book.started(&execution, "m1".into(), Some("head".into()), at);
    let status = |book: &Book| find(book, &execution).status;
    assert!(
        book.observe("m1", view(TaskStatus::SwitchingAgent), at)
            .is_none()
    );
    assert_eq!(status(&book), ExecutionStatus::Running);
    assert!(
        book.observe("m1", view(TaskStatus::AwaitingUser), at)
            .is_none()
    );
    assert_eq!(status(&book), ExecutionStatus::AwaitingUser);
    assert!(book.observe("m1", view(TaskStatus::Running), at).is_none());
    assert_eq!(status(&book), ExecutionStatus::Running);
    assert!(
        book.observe("m1", view(TaskStatus::WaitingForQuota), at)
            .is_none()
    );
    assert_eq!(status(&book), ExecutionStatus::AwaitingUser);
    assert!(book.observe("m1", view(TaskStatus::Idle), at).is_none());
    assert_eq!(status(&book), ExecutionStatus::AwaitingUser);
    let done = ManagedView {
        status: TaskStatus::Completed,
        providers: vec![
            AgentProvider::Claude,
            AgentProvider::Claude,
            AgentProvider::Codex,
            AgentProvider::Claude,
        ],
    };
    let finished = book.observe("m1", done, at + 5).unwrap();
    assert_eq!(
        finished,
        Finished {
            execution_id: execution.clone(),
            schedule_id: id.clone(),
            repository_id: REPO.into(),
            base_head: Some("head".into()),
        }
    );
    let record = find(&book, &execution);
    assert_eq!(record.status, ExecutionStatus::Completed);
    assert_eq!(record.completed_at, Some(at + 5));
    assert_eq!(
        record.providers,
        vec![
            AgentProvider::Claude,
            AgentProvider::Codex,
            AgentProvider::Claude
        ]
    );
    assert_eq!(book.schedules[0].last_run_at, Some(at + 5));
    book.record_outcome(&execution, (0..250).map(|i| format!("f{i}")).collect());
    assert_eq!(find(&book, &execution).changed_files.len(), 200);
    book.record_outcome(&execution, vec!["later".into()]);
    assert_eq!(find(&book, &execution).changed_files.len(), 200);
    assert!(
        book.observe("m1", view(TaskStatus::Running), at + 10)
            .is_none()
    );
    assert!(
        book.observe("m1", view(TaskStatus::Failed), at + 10)
            .is_none()
    );
    let record = find(&book, &execution);
    assert_eq!(record.status, ExecutionStatus::Completed);
    assert_eq!(record.completed_at, Some(at + 5));
}

#[test]
fn start_failure_marks_execution_failed() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    book.start_failed(&execution, "시작 실패".into(), at);
    let record = find(&book, &execution);
    assert_eq!(record.status, ExecutionStatus::Failed);
    assert_eq!(record.error.as_deref(), Some("시작 실패"));
    assert_eq!(record.completed_at, Some(at));
    assert!(book.ready().is_empty());
}

#[test]
fn reconcile_marks_deleted_task_cancelled_but_keeps_final() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let done = run_once(&mut book, &id, "m-done", at);
    let live = book.enqueue_manual(&id, at + 10).unwrap();
    book.started(&live, "m-live".into(), None, at + 10);
    assert_eq!(
        book.open_managed(),
        vec![(REPO.to_string(), "m-live".to_string())]
    );
    let views = HashMap::from([("m-live".to_string(), Some(view(TaskStatus::Paused)))]);
    assert!(book.reconcile(views, at + 20).is_empty());
    assert_eq!(find(&book, &live).status, ExecutionStatus::AwaitingUser);
    assert!(book.reconcile(HashMap::new(), at + 25).is_empty());
    assert_eq!(find(&book, &live).status, ExecutionStatus::AwaitingUser);
    let finished = book.reconcile(HashMap::from([("m-live".to_string(), None)]), at + 30);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].execution_id, live);
    let cancelled = find(&book, &live);
    assert_eq!(cancelled.status, ExecutionStatus::Cancelled);
    assert_eq!(
        cancelled.error.as_deref(),
        Some("연결된 작업 기록이 삭제됨")
    );
    assert!(cancelled.task_removed);
    let kept = find(&book, &done);
    assert_eq!(kept.status, ExecutionStatus::Completed);
    assert!(!kept.task_removed);
    assert!(kept.error.is_none());
}

#[test]
fn overdue_running_is_failed_only_while_alive() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 07:30"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    book.started(&execution, "m1".into(), None, at);
    let limit = at + 60 * 60_000;
    assert_eq!(book.wake_at(at), Some(limit + 1));
    assert!(book.overdue(limit + 1, |_| false).is_empty());
    assert!(book.wake_at(limit + 1).is_some_and(|at| at > limit + 1));
    assert!(book.overdue(limit, |_| true).is_empty());
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Running);
    assert_eq!(
        book.overdue(limit + 1, |managed| managed == "m1"),
        vec![(
            "m1".to_string(),
            Finished {
                execution_id: execution.clone(),
                schedule_id: id.clone(),
                repository_id: REPO.into(),
                base_head: None,
            }
        )]
    );
    let failed = find(&book, &execution);
    assert_eq!(failed.status, ExecutionStatus::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("실행 시간 제한 초과, 작업은 일시 중지되어 재개 가능")
    );
    assert!(book.overdue(limit + 2, |_| true).is_empty());
    assert!(
        book.observe("m1", view(TaskStatus::Paused), limit + 3)
            .is_none()
    );
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Failed);

    let waiting = book.enqueue_manual(&id, at).unwrap();
    book.started(&waiting, "m2".into(), None, at);
    book.observe("m2", view(TaskStatus::AwaitingUser), at);
    assert!(book.overdue(limit + 1, |_| true).is_empty());
    assert_eq!(find(&book, &waiting).status, ExecutionStatus::AwaitingUser);
}

#[test]
fn disabling_cancels_waiting_executions() {
    let (mut book, id) = created(daily("2026-12-01", "07:00"), seoul("2026-12-01 06:00"));
    book.collect_due(seoul("2026-12-03 08:00"));
    let confirm = latest_id(&book, &id);
    let manual = book.enqueue_manual(&id, seoul("2026-12-03 08:01")).unwrap();
    assert_eq!(find(&book, &manual).status, ExecutionStatus::Pending);
    book.set_enabled(&id, false, seoul("2026-12-03 08:02"))
        .unwrap();
    assert_eq!(find(&book, &confirm).status, ExecutionStatus::Cancelled);
    assert_eq!(find(&book, &manual).status, ExecutionStatus::Cancelled);
    assert!(book.ready().is_empty());
    assert_eq!(book.wake_at(seoul("2026-12-03 08:02")), None);
    book.collect_due(seoul("2026-12-04 07:00") + 30_000);
    assert_eq!(book.executions(&id).unwrap().len(), 2);

    let manual = book.enqueue_manual(&id, seoul("2026-12-04 08:00")).unwrap();
    assert_eq!(book.ready(), vec![manual]);

    let now = seoul("2026-12-10 12:00");
    book.set_enabled(&id, true, now).unwrap();
    assert_eq!(
        book.schedules[0].next_run_at,
        Some(seoul("2026-12-11 07:00"))
    );
    book.collect_due(seoul("2026-12-11 07:00") + 30_000);
    assert_eq!(book.schedules[0].missed_count, 3);
    assert!(book.set_enabled("missing", true, now).is_err());
}

#[test]
fn deleted_schedule_never_dispatches() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    assert_eq!(book.ready().len(), 1);
    book.delete(&id).unwrap();
    assert!(book.ready().is_empty());
    assert!(book.executions.is_empty());
    assert!(book.executions(&id).is_err());
    assert!(book.delete(&id).is_err());
    assert!(book.enqueue_manual(&id, seoul("2026-12-02 08:00")).is_err());
}

#[test]
fn prunable_keeps_latest_ten() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    for i in 0..13 {
        run_once(&mut book, &id, &format!("m{i}"), at + i * 1_000);
    }
    let pruned = book.prunable(&id, |managed| managed != "m0");
    assert_eq!(
        pruned,
        vec![
            (REPO.to_string(), "m2".to_string()),
            (REPO.to_string(), "m1".to_string())
        ]
    );
    let removed: Vec<_> = book
        .executions
        .iter()
        .filter(|e| e.task_removed)
        .filter_map(|e| e.managed_task_id.clone())
        .collect();
    assert_eq!(removed, vec!["m1".to_string(), "m2".to_string()]);
    assert!(book.prunable(&id, |managed| managed != "m0").is_empty());
}

#[test]
fn history_is_capped_at_fifty() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 06:30");
    let open = book.enqueue_manual(&id, at).unwrap();
    book.started(&open, "m-open".into(), None, at);
    book.observe("m-open", view(TaskStatus::AwaitingUser), at);
    for day in 0..54 {
        book.collect_due(seoul("2026-12-02 07:00") + day * 86_400_000 + 30_000);
    }
    let list = book.executions(&id).unwrap();
    assert_eq!(list.len(), 50);
    assert_eq!(
        list[0].scheduled_at,
        seoul("2026-12-02 07:00") + 53 * 86_400_000
    );
    assert_eq!(list[49].id, open);
    assert!(
        list[..49]
            .iter()
            .all(|e| e.status == ExecutionStatus::Skipped)
    );
}

#[test]
fn once_schedule_runs_once() {
    let mut value = input("한 번만 실행한다");
    value.schedule = schedule(ScheduleKind::Once, SEOUL, "2026-12-02", Some("09:00"));
    let (mut book, id) = created(value, seoul("2026-12-02 08:00"));
    assert_eq!(
        book.schedules[0].next_run_at,
        Some(seoul("2026-12-02 09:00"))
    );
    book.collect_due(seoul("2026-12-02 09:00") + 30_000);
    let task = &book.schedules[0];
    assert_eq!(task.next_run_at, None);
    assert!(task.enabled);
    book.collect_due(seoul("2026-12-03 09:00"));
    assert_eq!(
        history(&book, &id),
        vec![(ExecutionStatus::Pending, Trigger::Schedule)]
    );
    assert_eq!(book.wake_at(seoul("2026-12-03 09:00")), None);
}

#[test]
fn create_rejects_sixty_fifth_schedule() {
    let mut book = Book::default();
    let now = seoul("2026-12-02 06:00");
    let mut ids = std::collections::HashSet::new();
    for _ in 0..64 {
        let task = book
            .create(daily("2026-12-02", "07:00"), "/tmp/repo".into(), now)
            .unwrap();
        assert_eq!(task.title, "야간 점검을 실행한다");
        assert!(uuid::Uuid::parse_str(&task.id).is_ok());
        ids.insert(task.id);
    }
    assert_eq!(ids.len(), 64);
    assert!(
        book.create(daily("2026-12-02", "07:00"), "/tmp/repo".into(), now)
            .is_err()
    );
    assert_eq!(book.list().schedules.len(), 64);
    let mut empty = Book::default();
    assert!(empty.create(input("  "), "/tmp/repo".into(), now).is_err());
    assert!(empty.schedules.is_empty());
}

#[test]
fn enabling_enabled_schedule_keeps_due_occurrence() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let due = seoul("2026-12-02 07:00");
    book.set_enabled(&id, true, due + 30_000).unwrap();
    assert_eq!(book.schedules[0].next_run_at, Some(due));
    assert_eq!(book.schedules[0].updated_at, seoul("2026-12-02 06:00"));
    book.collect_due(due + 30_000);
    assert_eq!(
        history(&book, &id),
        vec![(ExecutionStatus::Pending, Trigger::Schedule)]
    );
}

#[test]
fn record_outcome_applies_once_after_final() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    book.started(&execution, "m1".into(), None, at);
    book.record_outcome(&execution, vec!["early".into()]);
    assert!(find(&book, &execution).changed_files.is_empty());
    book.observe("m1", view(TaskStatus::Completed), at + 1)
        .unwrap();
    book.record_outcome(&execution, Vec::new());
    book.record_outcome(&execution, vec!["late".into()]);
    assert!(find(&book, &execution).changed_files.is_empty());
}

#[test]
fn scheduler_open_creates_schedule_file_lazily() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auto-agent");
    let scheduler = super::Scheduler::open(path.clone()).unwrap();
    assert!(scheduler.list().schedules.is_empty());
    assert!(scheduler.list().latest.is_empty());
    assert!(path.is_dir());
    assert!(!path.join("schedules.json").exists());
}

#[test]
fn started_rejects_cancelled_or_deleted_execution() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    assert!(book.dispatchable(&execution));
    assert_eq!(
        book.apply_gate(&execution, Gate::Ready, at),
        GateOutcome::Dispatch
    );
    book.set_enabled(&id, false, at + 1).unwrap();
    assert!(!book.dispatchable(&execution));
    assert!(!book.started(&execution, "m1".into(), None, at + 2));
    let record = find(&book, &execution);
    assert_eq!(record.status, ExecutionStatus::Cancelled);
    assert!(record.managed_task_id.is_none());
    assert_eq!(book.running_count(), 0);

    book.set_enabled(&id, true, at + 3).unwrap();
    let execution = book.enqueue_manual(&id, at + 4).unwrap();
    book.delete(&id).unwrap();
    assert!(!book.dispatchable(&execution));
    assert!(!book.started(&execution, "m2".into(), None, at + 5));
}

#[test]
fn resumed_run_after_awaiting_user_waives_runtime_limit() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 07:30"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    book.started(&execution, "m1".into(), None, at);
    let limit = at + 60 * 60_000;
    assert!(!find(&book, &execution).limit_waived);
    book.observe("m1", view(TaskStatus::AwaitingUser), at + 10);
    assert!(find(&book, &execution).limit_waived);
    book.observe("m1", view(TaskStatus::Running), limit + 10);
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Running);
    assert!(book.overdue(limit + 20, |_| true).is_empty());
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Running);
    assert_eq!(book.wake_at(at + 20), book.schedules[0].next_run_at);

    let paused = book.enqueue_manual(&id, limit + 30);
    assert!(paused.is_err());
    book.observe("m1", view(TaskStatus::Completed), limit + 40);
    let later = book.enqueue_manual(&id, limit + 50).unwrap();
    book.started(&later, "m2".into(), None, limit + 50);
    let views = HashMap::from([("m2".to_string(), Some(view(TaskStatus::Paused)))]);
    book.reconcile(views, limit + 60);
    assert!(find(&book, &later).limit_waived);
}

#[test]
fn busy_at_launch_keeps_execution_pending() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let execution = book.enqueue_manual(&id, at).unwrap();
    assert_eq!(
        book.apply_gate(&execution, Gate::Ready, at),
        GateOutcome::Dispatch
    );
    let busy = || Gate::Busy("같은 Worktree에서 Agent가 실행 중".into());
    assert_eq!(book.apply_gate(&execution, busy(), at), GateOutcome::Wait);
    let record = find(&book, &execution);
    assert_eq!(record.status, ExecutionStatus::Pending);
    assert_eq!(record.waiting_since, Some(at));
    assert_eq!(book.ready(), vec![execution.clone()]);
    assert_eq!(
        book.apply_gate(&execution, Gate::Ready, at + 1_000),
        GateOutcome::Dispatch
    );
    assert_eq!(
        book.apply_gate(&execution, busy(), at + 1_800_001),
        GateOutcome::Failed
    );
    assert_eq!(find(&book, &execution).status, ExecutionStatus::Failed);
}

#[test]
fn removed_managed_task_marks_final_executions() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let swept = run_once(&mut book, &id, "m-swept", at);
    let kept = run_once(&mut book, &id, "m-kept", at + 10);
    let open = book.enqueue_manual(&id, at + 20).unwrap();
    book.started(&open, "m-open".into(), None, at + 20);
    assert_eq!(
        book.linked_final(),
        vec![
            (REPO.to_string(), "m-swept".to_string()),
            (REPO.to_string(), "m-kept".to_string())
        ]
    );
    book.mark_removed(&["m-swept".to_string(), "m-open".to_string()].into());
    let record = find(&book, &swept);
    assert!(record.task_removed);
    assert_eq!(record.status, ExecutionStatus::Completed);
    assert!(record.error.is_none());
    assert!(!find(&book, &kept).task_removed);
    assert!(!find(&book, &open).task_removed);
    assert_eq!(find(&book, &open).status, ExecutionStatus::Running);
    assert_eq!(
        book.linked_final(),
        vec![(REPO.to_string(), "m-kept".to_string())]
    );
}

#[test]
fn list_prefers_confirmation_then_open_then_pending() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 06:30");
    let open = book.enqueue_manual(&id, at).unwrap();
    book.started(&open, "m1".into(), None, at);
    book.collect_due(seoul("2026-12-02 07:00") + 30_000);
    let list = book.list();
    assert_eq!(list.latest.len(), 1);
    assert_eq!(list.latest[0].id, open);
    assert_eq!(list.overlapped, vec![id.clone()]);

    book.observe("m1", view(TaskStatus::Completed), at + 10);
    let list = book.list();
    assert_eq!(list.latest[0].status, ExecutionStatus::Skipped);
    assert_eq!(list.overlapped, vec![id.clone()]);

    let pending = book.enqueue_manual(&id, at + 20).unwrap();
    let list = book.list();
    assert_eq!(list.latest[0].id, pending);
    assert!(list.overlapped.is_empty());

    let (mut book, id) = created(daily("2026-12-01", "07:00"), seoul("2026-12-01 06:00"));
    book.collect_due(seoul("2026-12-03 08:00"));
    let confirm = latest_id(&book, &id);
    let manual = book.enqueue_manual(&id, seoul("2026-12-03 08:01")).unwrap();
    book.started(&manual, "m2".into(), None, seoul("2026-12-03 08:01"));
    assert_eq!(book.list().latest[0].id, confirm);
    assert_eq!(
        find(&book, &confirm).status,
        ExecutionStatus::AwaitingConfirmation
    );
}

#[test]
fn manual_run_is_rejected_while_blocked() {
    let (mut book, id) = created(daily("2026-12-02", "07:00"), seoul("2026-12-02 06:00"));
    let at = seoul("2026-12-02 08:00");
    let open = book.enqueue_manual(&id, at).unwrap();
    assert_eq!(
        book.enqueue_manual(&id, at + 1),
        Err("이전 실행이 아직 끝나지 않아 지금 실행할 수 없습니다.".to_string())
    );
    book.started(&open, "m1".into(), None, at);
    assert!(book.enqueue_manual(&id, at + 2).is_err());
    assert_eq!(book.executions(&id).unwrap().len(), 1);
    book.observe("m1", view(TaskStatus::Completed), at + 3);
    assert!(book.enqueue_manual(&id, at + 4).is_ok());
}

#[test]
fn workspace_prompt_scopes_output_to_a_readable_schedule_folder() {
    let mut value = daily("2026-12-01", "07:00");
    value.title = Some("아침 뉴스 / 요약!".into());
    let (book, id) = created(value, seoul("2026-12-01 06:00"));
    let task = book.list().schedules.into_iter().find(|task| task.id == id).unwrap();

    let folder = super::dispatch::workspace_folder(&task);
    assert_eq!(folder, format!("아침-뉴스-요약-{}", &id[..8]));
    let prompt = super::dispatch::workspace_prompt(&task);
    assert!(prompt.contains(&format!("`{folder}/`")));
    assert!(prompt.ends_with("야간 점검을 실행한다"));
}
