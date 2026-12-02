use super::cron::{self, Cron};
use super::model::{Schedule, ScheduleKind};
use chrono::{DateTime, Datelike, Days, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;

const SEARCH_DAYS: u64 = 366;
const DUE_LIMIT: u32 = 100_000;
const MIN_INTERVAL_MS: u64 = 900_000;
const INTERVAL_SAMPLES: usize = 200;
const MAX_GAP_MINUTES: i64 = 180;

fn timezone(name: &str) -> Result<Tz, String> {
    name.parse()
        .map_err(|_| format!("알 수 없는 시간대입니다: {name}"))
}

fn start_date(text: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| format!("시작 날짜 형식이 올바르지 않습니다: {text}"))
}

fn time_of_day(text: Option<&str>) -> Result<(u32, u32), String> {
    let text = text.ok_or("실행 시각이 필요합니다")?;
    let invalid = || format!("실행 시각 형식이 올바르지 않습니다: {text}");
    let (hour, minute) = text.split_once(':').ok_or_else(invalid)?;
    if hour.len() != 2
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let hour: u32 = hour.parse().map_err(|_| invalid())?;
    let minute: u32 = minute.parse().map_err(|_| invalid())?;
    if hour > 23 || minute > 59 {
        return Err(invalid());
    }
    Ok((hour, minute))
}

fn to_millis(time: DateTime<Tz>) -> Option<u64> {
    u64::try_from(time.timestamp_millis()).ok()
}

fn local_to_millis(tz: Tz, naive: NaiveDateTime) -> Option<u64> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(time) | LocalResult::Ambiguous(time, _) => to_millis(time),
        LocalResult::None => (1..=MAX_GAP_MINUTES).find_map(|minutes| {
            match tz.from_local_datetime(&(naive + Duration::minutes(minutes))) {
                LocalResult::Single(time) | LocalResult::Ambiguous(time, _) => to_millis(time),
                LocalResult::None => None,
            }
        }),
    }
}

fn at(tz: Tz, date: NaiveDate, (hour, minute): (u32, u32)) -> Option<u64> {
    local_to_millis(tz, date.and_hms_opt(hour, minute, 0)?)
}

struct Plan {
    tz: Tz,
    cron: Option<Cron>,
    time: (u32, u32),
}

impl Plan {
    fn new(schedule: &Schedule) -> Result<Self, String> {
        let tz = timezone(&schedule.timezone)?;
        start_date(&schedule.start_date)?;
        match schedule.kind {
            ScheduleKind::Custom => {
                let expr = schedule.cron.as_deref().ok_or("cron 식이 필요합니다")?;
                Ok(Self {
                    tz,
                    cron: Some(cron::parse(expr)?),
                    time: (0, 0),
                })
            }
            kind => {
                let time = time_of_day(schedule.time_of_day.as_deref())?;
                if kind == ScheduleKind::Weekly {
                    if schedule.weekdays.is_empty() {
                        return Err("요일을 하나 이상 선택해야 합니다".into());
                    }
                    if schedule.weekdays.iter().any(|day| *day > 6) {
                        return Err("요일은 0(일)부터 6(토)까지여야 합니다".into());
                    }
                }
                Ok(Self {
                    tz,
                    cron: None,
                    time,
                })
            }
        }
    }

    fn runs_on(&self, schedule: &Schedule, date: NaiveDate) -> bool {
        match schedule.kind {
            ScheduleKind::Once | ScheduleKind::Daily => true,
            ScheduleKind::Weekdays => date.weekday().num_days_from_monday() < 5,
            ScheduleKind::Weekly => schedule
                .weekdays
                .contains(&(date.weekday().num_days_from_sunday() as u8)),
            ScheduleKind::Custom => self
                .cron
                .as_ref()
                .is_some_and(|cron| cron.matches_date(date)),
        }
    }

    fn day_times(&self, date: NaiveDate) -> Vec<u64> {
        let candidates = match &self.cron {
            Some(cron) => cron.times(),
            None => vec![self.time],
        };
        let mut times: Vec<u64> = candidates
            .into_iter()
            .filter_map(|time| at(self.tz, date, time))
            .collect();
        times.sort_unstable();
        times.dedup();
        times
    }
}

pub fn resolve(schedule: &mut Schedule) -> Result<(), String> {
    let plan = Plan::new(schedule)?;
    let date = start_date(&schedule.start_date)?;
    let start = if schedule.kind == ScheduleKind::Once {
        at(plan.tz, date, plan.time)
    } else {
        at(plan.tz, date, (0, 0))
    };
    schedule.start_at = start.ok_or("시작 시각을 계산할 수 없습니다")?;
    if schedule.kind == ScheduleKind::Custom {
        let runs = preview(
            schedule,
            schedule.start_at.saturating_sub(1),
            INTERVAL_SAMPLES,
        );
        if runs.is_empty() {
            return Err("366일 안에 실행되는 일정이 없습니다".into());
        }
        if runs
            .windows(2)
            .any(|pair| pair[1] - pair[0] < MIN_INTERVAL_MS)
        {
            return Err("cron 실행 간격은 15분 이상이어야 합니다".into());
        }
    }
    Ok(())
}

pub fn next_after(schedule: &Schedule, after: u64) -> Option<u64> {
    if schedule.kind == ScheduleKind::Once {
        return (schedule.start_at > after).then_some(schedule.start_at);
    }
    find_next(schedule, &Plan::new(schedule).ok()?, after)
}

fn find_next(schedule: &Schedule, plan: &Plan, after: u64) -> Option<u64> {
    let begin = DateTime::from_timestamp_millis(i64::try_from(after).ok()?)?
        .with_timezone(&plan.tz)
        .date_naive()
        .max(start_date(&schedule.start_date).ok()?);
    let floor = after.max(schedule.start_at.saturating_sub(1));
    (0..SEARCH_DAYS)
        .filter_map(|offset| begin.checked_add_days(Days::new(offset)))
        .filter(|date| plan.runs_on(schedule, *date))
        .find_map(|date| plan.day_times(date).into_iter().find(|time| *time > floor))
}

fn occurrences(schedule: &Schedule, after: u64, limit: usize) -> Vec<u64> {
    let mut runs = Vec::new();
    if schedule.kind == ScheduleKind::Once {
        runs.extend(next_after(schedule, after));
        return runs;
    }
    let Ok(plan) = Plan::new(schedule) else {
        return runs;
    };
    let mut cursor = after;
    while runs.len() < limit {
        let Some(time) = find_next(schedule, &plan, cursor) else {
            break;
        };
        runs.push(time);
        cursor = time;
    }
    runs
}

pub fn due(schedule: &Schedule, after: u64, now: u64) -> (u32, Option<u64>) {
    let mut count = 0;
    let mut latest = None;
    let mut cursor = after;
    let plan = Plan::new(schedule).ok();
    while count < DUE_LIMIT {
        let next = match (&plan, schedule.kind) {
            (Some(plan), kind) if kind != ScheduleKind::Once => find_next(schedule, plan, cursor),
            _ => next_after(schedule, cursor),
        };
        match next {
            Some(time) if time <= now => {
                count += 1;
                latest = Some(time);
                cursor = time;
            }
            _ => break,
        }
    }
    (count, latest)
}

pub fn preview(schedule: &Schedule, now: u64, count: usize) -> Vec<u64> {
    occurrences(schedule, now, count)
}
