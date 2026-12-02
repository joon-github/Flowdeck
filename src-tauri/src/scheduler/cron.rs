use chrono::{Datelike, NaiveDate};

#[derive(Clone, Debug)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    any_day: bool,
    any_weekday: bool,
}

pub fn parse(expr: &str) -> Result<Cron, String> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields[..] else {
        return Err("cron 식은 5개 필드(분 시 일 월 요일)여야 합니다".into());
    };
    Ok(Cron {
        minutes: field(minute, 0, 59, "분")?,
        hours: field(hour, 0, 23, "시")?,
        days: field(day, 1, 31, "일")?,
        months: field(month, 1, 12, "월")?,
        weekdays: field(weekday, 0, 6, "요일")?,
        any_day: day == "*",
        any_weekday: weekday == "*",
    })
}

fn field(text: &str, min: u32, max: u32, name: &str) -> Result<u64, String> {
    let invalid = || format!("cron {name} 필드가 올바르지 않습니다: {text}");
    let number = |value: &str| -> Result<u32, String> {
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        let parsed: u32 = value.parse().map_err(|_| invalid())?;
        if parsed < min || parsed > max {
            return Err(invalid());
        }
        Ok(parsed)
    };
    let mut bits = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => {
                let step = number_step(step).ok_or_else(invalid)?;
                (range, Some(step))
            }
            None => (part, None),
        };
        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((start, end)) = range.split_once('-') {
            (number(start)?, number(end)?)
        } else {
            let start = number(range)?;
            (start, if step.is_some() { max } else { start })
        };
        if start > end {
            return Err(invalid());
        }
        for value in (start..=end).step_by(step.unwrap_or(1) as usize) {
            bits |= 1 << value;
        }
    }
    Ok(bits)
}

fn number_step(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok().filter(|step| *step > 0)
}

impl Cron {
    pub fn matches_date(&self, date: NaiveDate) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().num_days_from_sunday()) != 0;
        match (self.any_day, self.any_weekday) {
            (false, false) => day || weekday,
            (false, true) => day,
            (true, false) => weekday,
            (true, true) => true,
        }
    }

    pub fn times(&self) -> Vec<(u32, u32)> {
        (0..24)
            .filter(|hour| self.hours & (1 << hour) != 0)
            .flat_map(|hour| {
                (0..60)
                    .filter(|minute| self.minutes & (1 << minute) != 0)
                    .map(move |minute| (hour, minute))
            })
            .collect()
    }
}
