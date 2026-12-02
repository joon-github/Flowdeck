use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleKind {
    Once,
    Daily,
    Weekdays,
    Weekly,
    Custom,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub kind: ScheduleKind,
    pub timezone: String,
    pub start_date: String,
    #[serde(default)]
    pub start_at: u64,
    pub time_of_day: Option<String>,
    #[serde(default)]
    pub weekdays: Vec<u8>,
    pub cron: Option<String>,
}
