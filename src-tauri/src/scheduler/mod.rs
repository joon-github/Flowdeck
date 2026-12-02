mod cron;
mod engine;
mod model;
mod store;
mod timing;

pub struct Scheduler;

impl Scheduler {
    pub fn observe(&self, _app: &tauri::AppHandle, _task: &crate::orchestration::Task) {}
}

#[cfg(test)]
mod tests;
