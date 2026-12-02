# Task Scheduler Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 홈 화면에서 Agent 작업을 1회/반복 예약하고, Rust 백엔드가 기존 Auto Agent(Manager)로 실행하며 실행 기록을 남긴다.

**Architecture:** `src-tauri/src/scheduler/`에 순수 로직(일정 계산 `timing`/`cron`, 상태 전이 `engine`)과 런타임(Tokio 루프, 사전 검증, 디스패치)을 분리한다. 실행은 `orchestration::Manager::create_with_provider` → `start`를 재사용하고, `emit_task` 훅 + 대조(reconcile)로 실행 기록을 갱신한다. 프런트는 `src/features/scheduler/`에서 예약 Popover와 목록만 담당한다.

**Tech Stack:** Rust(Tauri 2, Tokio, chrono, chrono-tz, serde), React 19 + TypeScript, Zustand, Vitest + Testing Library, lucide-react

**Spec:** `docs/superpowers/specs/2026-12-02-task-scheduler-design.md`

## Global Constraints

- 커밋·푸시하지 않는다. 작업 트리에 다른 기능의 미커밋 변경(agent-review, review-delivery)이 있으며 보존한다. 각 Task의 마지막 단계는 "커밋" 대신 `git diff --stat`로 변경 범위 확인이다.
- 시간 값은 Unix epoch 밀리초(`crate::repository::timestamp()`).
- 오류 메시지·UI 문구는 한국어.
- IPC 입력은 Rust에서 검증. Git에는 인수 배열과 등록된 작업 경로만 전달.
- 상수(spec 고정값): 누락 판정 `120_000`ms, 루프 최대 대기 `300_000`ms, 대기(Busy) 한도 `1_800_000`ms, 예약 최대 `64`, 예약당 실행 기록 `50`, 예약당 보존 종료 Managed Task `10`, 동시 예약 실행 `2`, cron 최소 간격 `15`분, `max_runtime_minutes` `5..=720` 기본 `120`, 변경 파일 최대 `200`, 제목 `1..=80`자.
- 기본값: `missed_run_policy = confirm`, `overlap_policy = skip`, `enabled = true`, 시간대 = 프런트 `Intl.DateTimeFormat().resolvedOptions().timeZone`.
- 권한 자동 승인 금지, 사용자 작업 종료·Git 변경 삭제 금지, 결과 미확인 실행을 completed로 표시 금지.
- 검증 명령: `pnpm typecheck`, `pnpm test`, `pnpm build`, `cd src-tauri && cargo test`.

## Review Focus

1. 디스패치 직후 앱이 비정상 종료 후 재실행 → 같은 예정 시각을 다시 실행하지 않는다 (Task 3 `restart_does_not_rerun_processed_occurrence`).
2. DST 전환일(America/New_York 2026-03-08 02:30, 2026-11-01 01:30)의 매일 예약 → 각각 03:00에 한 번, 01:30(이른 쪽)에 한 번 실행 (Task 1 `dst_gap_shifts_forward`, `dst_overlap_runs_once`).
3. 06:30에 07:00 예약을 06:00으로 수정 → 오늘 즉시 실행하지 않고 내일 06:00 (Task 3 `editing_time_does_not_fire_past_occurrence`).
4. 실행 후 시스템 시계가 뒤로 이동 → 같은 예정 시각을 다시 실행하지 않는다 (Task 3 `clock_moved_back_does_not_rerun`).
5. 대기(pending/queue/confirm) 중 예약을 삭제·비활성화 → 이후 디스패치되지 않는다 (Task 3 `disabling_cancels_waiting_executions`, `deleted_schedule_never_dispatches`).

---

### Task 1: 일정 계산 (cron 파서 + timing)

**Files:**
- Modify: `src-tauri/Cargo.toml` (`chrono` features에 `"clock"` 추가, `chrono-tz = "0.10"` 추가)
- Create: `src-tauri/src/scheduler/mod.rs` (이 Task에서는 `mod cron; mod timing; mod model; #[cfg(test)] mod tests;`만), `src-tauri/src/scheduler/cron.rs`, `src-tauri/src/scheduler/timing.rs`, `src-tauri/src/scheduler/model.rs`(Schedule/ScheduleKind만), `src-tauri/src/scheduler/tests.rs`
- Modify: `src-tauri/src/lib.rs` (`mod scheduler;`)

**Interfaces:**
- Produces (`model.rs`, serde camelCase, enum은 lowercase):
  ```rust
  pub enum ScheduleKind { Once, Daily, Weekdays, Weekly, Custom }
  pub struct Schedule { pub kind: ScheduleKind, pub timezone: String, pub start_date: String,
      #[serde(default)] pub start_at: u64, pub time_of_day: Option<String>,
      #[serde(default)] pub weekdays: Vec<u8>, pub cron: Option<String> }
  ```
- Produces (`cron.rs`): `pub struct Cron` (비트셋), `pub fn parse(expr: &str) -> Result<Cron, String>`, `impl Cron { pub fn matches_date(&self, date: NaiveDate) -> bool; pub fn times(&self) -> Vec<(u32, u32)> /* (시, 분) 오름차순 */ }`
- Produces (`timing.rs`):
  - `pub fn resolve(schedule: &mut Schedule) -> Result<(), String>` — 검증 후 `start_at` 계산(once: start_date+time_of_day, 반복: start_date 00:00, 예약 시간대 기준)
  - `pub fn next_after(schedule: &Schedule, after: u64) -> Option<u64>` — `> after`이고 `>= start_at`인 가장 이른 발생
  - `pub fn due(schedule: &Schedule, after: u64, now: u64) -> (u32, Option<u64>)` — `(after, now]` 구간 발생 수와 가장 늦은 발생(반복 상한 100_000)
  - `pub fn preview(schedule: &Schedule, now: u64, count: usize) -> Vec<u64>`

- [ ] **Step 1: 실패하는 테스트 작성** (`scheduler/tests.rs`, 헬퍼 `fn ms(tz, "2026-03-08 03:00") -> u64`)

```rust
#[test] fn cron_parses_lists_ranges_steps() {
    let c = cron::parse("0,30 9-17/2 * * 1-5").unwrap();
    assert_eq!(c.times(), vec![(9,0),(9,30),(11,0),(11,30),(13,0),(13,30),(15,0),(15,30),(17,0),(17,30)]);
    assert!(cron::parse("* * * *").is_err());
    assert!(cron::parse("MON * * * *").is_err());
    assert!(cron::parse("60 * * * *").is_err());
}
#[test] fn cron_day_and_weekday_are_ored_when_both_set() { /* "0 9 1 * 1": 2026-06-01(월) 매치, 2026-06-08(월) 매치, 2026-06-02(화) 불일치 */ }
#[test] fn cron_rejects_interval_under_15_minutes() {
    assert!(resolve_custom("*/10 * * * *").is_err());
    assert!(resolve_custom("0,10 9 * * *").is_err());
    assert!(resolve_custom("*/15 * * * *").is_ok());
}
#[test] fn daily_next_is_today_or_tomorrow() { /* Asia/Seoul daily 07:00, after=오늘 06:59 → 오늘 07:00; after=오늘 07:00 → 내일 07:00 */ }
#[test] fn weekdays_skip_weekend() { /* 2026-12-04(금) 07:00 이후 → 2026-12-07(월) 07:00 */ }
#[test] fn weekly_uses_selected_days() { /* weekdays [0,3](일,수) */ }
#[test] fn once_fires_only_at_start() { /* next_after(start-1)=start, next_after(start)=None */ }
#[test] fn start_date_bounds_repeating() { /* start_date 미래 → 그 날짜 이전 발생 없음 */ }
#[test] fn dst_gap_shifts_forward() { /* America/New_York daily 02:30, after=2026-03-07 03:00 → 2026-03-08 03:00 local */ }
#[test] fn dst_overlap_runs_once() { /* America/New_York daily 01:30: after=2026-11-01 00:00 → 첫 01:30(EDT); next_after(그 값) → 2026-11-02 01:30 */ }
#[test] fn due_counts_missed_and_returns_latest() { /* daily 07:00, after=12-01 07:00, now=12-04 08:00 → (3, Some(12-04 07:00)) */ }
#[test] fn resolve_rejects_invalid_input() {
    // 알 수 없는 시간대, "25:00", weekly + 빈 weekdays, weekdays 7, custom + cron None, once 과거 여부는 검증하지 않음(Task 3에서 처리)
}
```

- [ ] **Step 2: 실패 확인** — Run: `cd src-tauri && cargo test scheduler::` / Expected: 컴파일 실패(모듈 없음)

- [ ] **Step 3: `cron.rs` 구현** — 5필드, 필드별 `*`, `n`, `a-b`, 목록, `/step`(`*/n`, `a-b/n`). 범위: 분 0-59, 시 0-23, 일 1-31, 월 1-12, 요일 0-6(7은 거부). 일·요일이 둘 다 `*`가 아니면 OR, 하나만 `*`면 다른 쪽만 적용.

- [ ] **Step 4: `timing.rs` 구현** — 모든 kind를 "로컬 날짜 반복 × 그날 후보 시각"으로 통일한다. 날짜 필터: daily=모두, weekdays=월~금, weekly=`weekdays` 포함, custom=`Cron::matches_date`+월. 후보 시각: custom=`times()`, 나머지=`time_of_day` 하나. 로컬→UTC 변환:

```rust
match tz.from_local_datetime(&naive) {
    LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => t,
    LocalResult::None => /* 1분씩 최대 180분 앞으로 밀어 첫 유효 시각 */,
}
```
  `after`의 로컬 날짜부터 최대 366일 탐색(once는 start_at 단일 비교). cron 최소 간격 검사는 `resolve`에서 `preview(…, 200)`의 인접 간격이 모두 `>= 900_000`인지 확인. Asia/Seoul처럼 DST 없는 시간대에서 `due`가 이 탐색을 반복 호출한다.

- [ ] **Step 5: 통과 확인** — Run: `cd src-tauri && cargo test scheduler::` / Expected: PASS
- [ ] **Step 6: 변경 범위 확인** — Run: `git diff --stat -- src-tauri` (커밋하지 않음)

---

### Task 2: 예약 모델·입력 검증·저장소

**Files:**
- Modify: `src-tauri/src/scheduler/model.rs`
- Create: `src-tauri/src/scheduler/store.rs`
- Test: `src-tauri/src/scheduler/tests.rs`

**Interfaces:**
- Consumes: `timing::resolve`, `orchestration` 저장 헬퍼 — `crate::orchestration`에 `pub(crate) use store::{atomic_write, private_dir};` 추가해 재사용.
- Produces (`model.rs`, serde camelCase; `Agent`/`ScheduleKind` lowercase, `MissedRunPolicy` kebab-case, `OverlapPolicy`/`Trigger` lowercase, `ExecutionStatus` snake_case):
  ```rust
  pub enum Agent { Claude, Codex, Cursor, Auto }          // impl Agent { pub fn provider(self) -> Option<Provider> }
  pub enum MissedRunPolicy { Skip, RunOnStartup, Confirm } // Default = Confirm
  pub enum OverlapPolicy { Skip, Queue }                   // Default = Skip
  pub enum ExecutionStatus { Pending, AwaitingConfirmation, Running, AwaitingUser, Completed, Failed, Skipped, Cancelled }
  impl ExecutionStatus { pub fn is_final(self) -> bool; pub fn is_open(self) -> bool /* Running|AwaitingUser */ }
  pub enum Trigger { Schedule, Manual, Missed }
  pub struct ScheduledTask { id, title, prompt, repository_id, worktree_path: PathBuf, agent, schedule: Schedule,
      enabled, missed_run_policy, overlap_policy, max_runtime_minutes: u32, next_run_at: Option<u64>,
      last_run_at: Option<u64>, last_scheduled_at: Option<u64>, missed_count: u32, created_at, updated_at }
  pub struct Execution { id, scheduled_task_id, managed_task_id: Option<String>, repository_id: String,
      scheduled_at: u64, started_at: Option<u64>, completed_at: Option<u64>, status: ExecutionStatus,
      trigger: Trigger, providers: Vec<Provider>, changed_files: Vec<String>, base_head: Option<String>,
      waiting_since: Option<u64>, task_removed: bool, error: Option<String> }
  pub struct ScheduleInput { pub title: Option<String>, pub prompt: String, pub repository_id: String,
      pub agent: Agent, pub schedule: Schedule, #[serde(default)] pub missed_run_policy: MissedRunPolicy,
      #[serde(default)] pub overlap_policy: OverlapPolicy, #[serde(default = "default_runtime")] pub max_runtime_minutes: u32 }
  #[derive(Default)] pub struct Book { pub schedules: Vec<ScheduledTask>, pub executions: Vec<Execution> }
  #[derive(Serialize)] pub struct ScheduleList { pub schedules: Vec<ScheduledTask>, pub latest: Vec<Execution> }
  ```
- Produces (`model.rs`): `pub fn validate_input(input: &mut ScheduleInput) -> Result<(), String>` — 프롬프트: trim 후 비어있지 않음, `<= 12_000`바이트, NUL 없음, `crate::context::redact(p) == p`; 제목: 없거나 비면 `prompt_title`(orchestration의 함수를 `pub(crate)`로 공개해 재사용), `1..=80`자; `max_runtime_minutes` `5..=720`; `timing::resolve`.
- Produces (`store.rs`): `pub fn open(dir: &Path) -> Result<Book, String>` (`schedules.json`, 없으면 기본값), `pub fn save(dir: &Path, book: &Book) -> Result<(), String>` (`atomic_write`).

- [ ] **Step 1: 실패하는 테스트 작성**

```rust
#[test] fn input_rejects_secret_or_oversized_prompt() { /* "token: ghp_…" 형태(redact가 바꾸는 값) → Err; 12_001바이트 → Err; 공백만 → Err */ }
#[test] fn input_defaults_title_from_prompt_and_limits_runtime() { /* title None → prompt 앞부분; max_runtime 4 / 721 → Err */ }
#[test] fn serde_uses_spec_wire_names() {
    // Agent::Auto → "auto", MissedRunPolicy::RunOnStartup → "run-on-startup",
    // ExecutionStatus::AwaitingConfirmation → "awaiting_confirmation", 필드 "nextRunAt", "missedRunPolicy"
}
#[test] fn store_round_trips_and_missing_file_is_empty() { /* tempdir: open → 빈 Book; save 후 open → 동일 */ }
```

- [ ] **Step 2: 실패 확인** — `cd src-tauri && cargo test scheduler::` / 컴파일 실패
- [ ] **Step 3: 구현** (위 Interfaces 그대로)
- [ ] **Step 4: 통과 확인** — `cd src-tauri && cargo test scheduler::` / PASS
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src-tauri`

---

### Task 3: 상태 전이 엔진 (순수 로직)

**Files:**
- Create: `src-tauri/src/scheduler/engine.rs` (`impl Book`)
- Test: `src-tauri/src/scheduler/tests.rs`

**Interfaces:**
- Consumes: Task 1, 2. `crate::orchestration::TaskStatus`(Task 4에서 `pub use`로 공개 — 이 Task에서 함께 `orchestration/mod.rs`의 `pub use model::{…}`에 `TaskStatus, UsageState` 추가).
- Produces (모두 `impl Book`, `now: u64` 주입):
  ```rust
  pub fn create(&mut self, input: ScheduleInput, worktree: PathBuf, now: u64) -> Result<ScheduledTask, String> // 64개 한도, id=Uuid v4, next_run_at 계산
  pub fn update(&mut self, id: &str, input: ScheduleInput, worktree: PathBuf, now: u64) -> Result<ScheduledTask, String>
  pub fn set_enabled(&mut self, id: &str, enabled: bool, now: u64) -> Result<(), String>
  pub fn delete(&mut self, id: &str) -> Result<(), String>
  pub fn list(&self) -> ScheduleList
  pub fn executions(&self, id: &str) -> Result<Vec<Execution>, String>   // 최신순
  pub fn collect_due(&mut self, now: u64) -> Due                          // 아래 규칙
  pub fn enqueue_manual(&mut self, id: &str, now: u64) -> Result<String, String> // trigger Manual, 비활성 허용, overlap 규칙 동일
  pub fn resolve_missed(&mut self, execution: &str, run: bool, now: u64) -> Result<(), String>
  pub fn ready(&self) -> Vec<String>       // 사전 검증 대상: status Pending이고 같은 예약에 열린 실행이 없는 실행 id
  pub fn apply_gate(&mut self, execution: &str, gate: Gate, now: u64) -> GateOutcome
  pub fn started(&mut self, execution: &str, managed: String, base_head: Option<String>, now: u64)
  pub fn start_failed(&mut self, execution: &str, error: String, now: u64)
  pub fn observe(&mut self, managed: &str, view: ManagedView, now: u64) -> Option<Finished>
  pub fn reconcile(&mut self, lookup: impl Fn(&str, &str) -> Option<ManagedView>, now: u64) -> Vec<Finished>
  pub fn overdue(&mut self, now: u64, alive: impl Fn(&str) -> bool) -> Vec<(String, String)> // (repository_id, managed_id) → 런타임이 Pause
  pub fn record_outcome(&mut self, execution: &str, changed_files: Vec<String>)
  pub fn prunable(&mut self, schedule: &str, removable: impl Fn(&str) -> bool) -> Vec<(String, String)> // 보존 10 초과분, task_removed=true 표시
  pub fn wake_at(&self, now: u64) -> Option<u64>   // min(next_run_at, Busy 재검사 now+300_000, 실행 제한 시각); 최종 대기는 런타임이 300_000으로 상한
  pub fn running_count(&self) -> usize
  ```
  ```rust
  pub struct Due { pub notifications: Vec<(String, String)> /* (title, body) */ }
  pub enum Gate { Ready, Busy(String), Blocked(String), RepositoryMissing }
  pub enum GateOutcome { Dispatch, Wait, Failed }
  pub struct ManagedView { pub status: TaskStatus, pub providers: Vec<Provider>, pub alive: bool }
  pub struct Finished { pub execution_id: String, pub schedule_id: String, pub repository_id: String, pub base_head: Option<String> }
  ```

규칙 (spec §6, §8 그대로):
- `collect_due`: `enabled && next_run_at <= now`인 예약마다 `(count, latest) = timing::due(s, last_scheduled_at.unwrap_or(start_at-1), now)`; `latest`가 없거나 `<= last_scheduled_at`이면 next만 재계산. `last_scheduled_at = latest`를 먼저 기록. `now - latest > 120_000`이면 누락: `missed_count += count`, 정책 skip→Skipped(error "앱이 실행 중이 아니어서 건너뜀 (N회 누락)"), run-on-startup→Pending(trigger Missed), confirm→AwaitingConfirmation + 알림("예약 실행 확인 필요"). 누락이 아니고 `count > 1`이면 `missed_count += count-1`. 같은 예약의 기존 AwaitingConfirmation은 Skipped로 바꾼다. 비누락은 Pending(trigger Schedule). 그 뒤 overlap: 같은 예약에 열린 실행(`is_open`)이 있으면 skip→새 실행 Skipped("이전 실행이 아직 끝나지 않음") + 그 예약에서 처음이면 알림 1회("이전 예약 실행 확인 필요"), queue→Pending 유지하되 이미 Pending이 있으면 새 것은 Skipped. `next_run_at = timing::next_after(s, max(now, latest))`, once는 처리 후 `None`. 예약당 실행 기록 50개 초과 시 오래된 `is_final` 기록 제거.
- `apply_gate`: Ready→Dispatch. Busy→`waiting_since` 없으면 now로 설정, `now - waiting_since > 1_800_000`이면 Failed("실행 조건이 충족되지 않음: {이유}") 아니면 Wait. Blocked→Failed(이유). RepositoryMissing→Failed("등록된 저장소를 찾을 수 없어 예약을 비활성화했습니다.") + 예약 `enabled=false`.
- `observe` 매핑: Running/SwitchingAgent/PreparingContext/StoppingAgent/LimitDetected→Running; AwaitingUser/Paused/WaitingForQuota→AwaitingUser; Completed/Failed/Cancelled→동일; Idle→변경 없음. `is_final`인 실행은 절대 바꾸지 않는다. 처음 final이 될 때 `completed_at`, `providers`(연속 중복 제거), 예약 `last_run_at` 기록 후 `Finished` 반환.
- `reconcile`: 열린/Running 실행의 Managed Task가 `lookup`에서 None이면 Cancelled("연결된 작업 기록이 삭제됨") + `task_removed=true`; 있으면 `observe`와 같은 매핑.
- `overdue`: Running이고 `alive(managed)`이며 `now - started_at > max_runtime_minutes*60_000` → Failed("실행 시간 제한 초과, 작업은 일시 중지되어 재개 가능") 고정, 반환.
- `set_enabled(false)`/`delete`/`update`: 해당 예약의 Pending·AwaitingConfirmation → Cancelled(`delete`는 기록째 제거). `update`는 `last_scheduled_at` 유지, `next_run_at = next_after(max(now, last_scheduled_at))`.
- `prunable`: 해당 예약 실행 중 `managed_task_id`가 있고 `!task_removed`이며 `removable(id)`(런타임: Managed 상태 Completed/Failed/Cancelled이고 job 없음)인 것을 `started_at` 최신순으로 10개 남기고 나머지 반환.

- [ ] **Step 1: 실패하는 테스트 작성** (`now`를 직접 주입)

```rust
#[test] fn due_occurrence_creates_pending_and_advances_next() {}
#[test] fn restart_does_not_rerun_processed_occurrence() {
    // collect_due 후 store::save → store::open → 같은 now로 collect_due → 실행 기록 1개 유지
}
#[test] fn clock_moved_back_does_not_rerun() { /* 07:00 처리 후 now=06:50로 collect_due → 새 실행 없음, next > last_scheduled_at */ }
#[test] fn editing_time_does_not_fire_past_occurrence() { /* now=06:30, 07:00→06:00 수정 → next_run_at=내일 06:00 */ }
#[test] fn missed_runs_follow_policy_and_count() {
    // 3일 누락: skip→Skipped 1건 + missed_count 3; run-on-startup→Pending(Missed) 1건; confirm→AwaitingConfirmation 1건 + 알림 1개
}
#[test] fn new_occurrence_supersedes_unanswered_confirmation() {}
#[test] fn overlap_skip_and_queue() {
    // 열린 실행 존재: skip→Skipped+알림(두 번째는 알림 없음); queue→Pending 1건, 추가 발생은 Skipped; ready()는 열린 실행 종료 전 비어 있음
}
#[test] fn busy_gate_fails_after_30_minutes() {}
#[test] fn missing_repository_disables_schedule() {}
#[test] fn observe_maps_status_and_freezes_final() {
    // Running→Running; AwaitingUser→AwaitingUser; Completed→Completed(Finished 반환); 이후 Running 관찰해도 Completed 유지
}
#[test] fn reconcile_marks_deleted_task_cancelled_but_keeps_final() {}
#[test] fn overdue_running_is_failed_only_while_alive() { /* alive=false(AwaitingUser 등)면 반환 없음 */ }
#[test] fn disabling_cancels_waiting_executions() {}
#[test] fn deleted_schedule_never_dispatches() { /* Pending 상태에서 delete → ready() 비어 있음 */ }
#[test] fn prunable_keeps_latest_ten() {}
#[test] fn history_is_capped_at_fifty() {}
#[test] fn once_schedule_runs_once() {}
#[test] fn create_rejects_sixty_fifth_schedule() {}
```

- [ ] **Step 2: 실패 확인** — `cd src-tauri && cargo test scheduler::` / 컴파일 실패
- [ ] **Step 3: `engine.rs` 구현** (규칙대로)
- [ ] **Step 4: 통과 확인** — `cd src-tauri && cargo test scheduler::` / PASS
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src-tauri`

---

### Task 4: Manager 훅과 Git 변경 파일 헬퍼

**Files:**
- Modify: `src-tauri/src/orchestration/mod.rs` (`emit_task`, 공개 범위, 새 메서드)
- Modify: `src-tauri/src/orchestration/monitor.rs` (`notify`를 `pub(crate)`)
- Modify: `src-tauri/src/git/mod.rs` (새 함수)
- Test: `src-tauri/src/git/tests.rs`

**Interfaces:**
- Produces:
  - `orchestration`: `pub use model::{TaskStatus, UsageState}`; `pub(crate) use monitor::notify;`; `pub(crate) fn prompt_title`; `pub(crate) use store::{atomic_write, private_dir}`
  - `Manager::task(&self, repository: &str, id: &str) -> Option<Task>`
  - `Manager::job_alive(&self, id: &str) -> bool` — `jobs` 포함 또는 `process_group` 생존
  - `emit_task(app, task)`: emit 후 `if let Some(s) = app.try_state::<crate::scheduler::Scheduler>() { s.observe(app, task) }` (Scheduler 타입은 Task 5에서 정의 — 이 Task에서는 `observe(&self, app: &AppHandle, task: &Task)`를 가진 빈 `Scheduler` 스텁을 `scheduler/mod.rs`에 둔다)
  - `git::changed_files(root: &Path, path_env: &OsStr, base: Option<&str>) -> Result<Vec<String>, String>` — `status()`의 staged/unstaged/conflicts/untracked 경로 ∪ (base가 있고 HEAD와 다르면) `git diff --name-only -z {base} HEAD`, 정렬·중복 제거

- [ ] **Step 1: 실패하는 테스트 작성** (`git/tests.rs`의 임시 저장소 헬퍼 재사용)

```rust
#[tokio::test] async fn changed_files_unions_worktree_and_new_commits() {
    // base 커밋 기록 → a.txt 커밋 추가 → b.txt 수정(미커밋) → c.txt 신규
    // changed_files(root, env, Some(base)) == ["a.txt", "b.txt", "c.txt"]
    // changed_files(root, env, None) == ["b.txt", "c.txt"]
}
```

- [ ] **Step 2: 실패 확인** — `cd src-tauri && cargo test changed_files` / FAIL
- [ ] **Step 3: 구현** (위 Interfaces)
- [ ] **Step 4: 통과 확인** — `cd src-tauri && cargo test` / 전체 PASS (기존 orchestration 테스트 회귀 없음)
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src-tauri`

---

### Task 5: Scheduler 런타임·사전 검증·디스패치·IPC

**Files:**
- Modify: `src-tauri/src/scheduler/mod.rs` (`Scheduler`, 루프)
- Create: `src-tauri/src/scheduler/dispatch.rs`, `src-tauri/src/commands/schedule.rs`
- Modify: `src-tauri/src/commands/mod.rs`, `src-tauri/src/lib.rs` (상태 등록, 루프 시작, 핸들러), `src-tauri/src/commands/failover.rs` (`failover_create_task`에 `provider: Option<Provider>`)

**Interfaces:**
- Consumes: Task 2~4 전부.
- Produces:
  ```rust
  pub struct Scheduler { directory: PathBuf, book: Mutex<Book>, wake: Notify }
  impl Scheduler {
      pub fn open(directory: PathBuf) -> Result<Self, String>   // Manager가 연 뒤에만 호출(journal.lock 보장)
      pub fn spawn(app: AppHandle)                               // 루프 시작
      pub fn list(&self) -> ScheduleList
      pub fn mutate<T>(&self, app: &AppHandle, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> // clone→f→save→교체→emit `schedule:updated`(ScheduleList)→wake
      pub fn observe(&self, app: &AppHandle, task: &Task)        // book.observe만, Finished면 후처리 spawn, wake
  }
  ```
  - 루프(`spawn`): `loop { tick(&app).await; let wait = wake_at 기반, 상한 300_000ms, 없으면 무기한; select!{ sleep(wait), wake.notified() } }`
  - `tick`: ① `reconcile`(lookup=`manager.task`) ② `collect_due` → 알림 ③ `overdue` → 각각 `manager.stop(app, repo, id, Stop::Pause)`(오류는 로그) ④ `ready()` 순회: `dispatch::gate(app, &schedule).await` → `apply_gate` → Dispatch면 `dispatch::launch` ⑤ Finished 후처리: `git::changed_files`(최대 200) → `record_outcome`, `prunable` → `manager.delete` ⑥ 변경 시 save+emit. **Scheduler 락을 쥔 채 Manager를 호출하지 않는다.**
  - 알림: `collect_due`의 알림과 `GateOutcome::Failed`/`start_failed`("예약 실행 실패", 본문 "{제목}\n{이유}")를 `orchestration::notify`로 보낸다. `manager.settings().notifications.completion`이 false면 보내지 않는다.
  - `dispatch::gate(app, schedule) -> Gate` — spec §9 순서: 저장소(`Workspace::repository`, 없으면 RepositoryMissing), `root_path == worktree_path` 및 디렉터리 존재(아니면 Blocked), `git::status`의 `in_progress.is_some()` 또는 HEAD 조회 실패 → Blocked, `terminals.has_agent_in` / `manager.reserves` → Busy("같은 Worktree에서 Agent가 실행 중"), `running_count() >= 2` → Busy("동시 실행 한도"), `!settings.enabled_for(repo)` → Blocked("이 프로젝트에서 Auto Agent 사용이 허용되지 않음"), 지정 Agent가 `enabled_providers`에 없거나 `manager.status()`에서 AuthenticationRequired/Unavailable/Exhausted → Blocked.
  - `dispatch::launch(app, execution) -> Result<(String, Option<String>), String>` — `state.registration` 락 → `create_with_provider(app, repo, path, Some(prompt), agent.provider())` → `start(app, repo, id, Launch::default(), None, vec![])`; 반환 `(managed_id, head)`. `start` 실패 시 Idle 작업을 `manager.delete`로 정리하고 Err.
  - IPC (`commands/schedule.rs`, 모두 `State<Scheduler>` 필요):
    `schedule_list() -> ScheduleList`, `schedule_create(input: ScheduleInput) -> ScheduledTask`(저장소 존재 확인 후 `worktree = repo.root_path`), `schedule_update(id, input)`, `schedule_set_enabled(id, enabled)`, `schedule_delete(id)`, `schedule_run_now(id) -> String`(실행 id), `schedule_resolve_missed(execution_id, run: bool)`, `schedule_executions(id) -> Vec<Execution>`, `schedule_preview(schedule: Schedule) -> Vec<u64>`(resolve 후 3개).
  - lib.rs: Manager 등록 성공 시 `scheduler::Scheduler::open(path.join("auto-agent"))` 등록; `repository_commands::restore` 이후 `Scheduler::spawn`.

- [ ] **Step 1: 빌드 확인용 테스트 작성** — `scheduler/tests.rs`

```rust
#[test] fn scheduler_open_creates_schedule_file_lazily() { /* tempdir에서 open → list() 비어 있음; mutate(create) 없이 파일 없음 */ }
```
  (`mutate`는 AppHandle이 필요하므로 런타임 경로는 Task 9의 수동 검수로 검증한다.)

- [ ] **Step 2: 구현** (위 Interfaces)
- [ ] **Step 3: 검증** — Run: `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings` / Expected: PASS, 경고 없음
- [ ] **Step 4: 변경 범위 확인** — `git diff --stat -- src-tauri`

---

### Task 6: 프런트 API·스토어·홈 입력창 Agent 선택

**Files:**
- Create: `src/services/tauri/schedule.ts`, `src/features/scheduler/useSchedules.ts`, `src/features/scheduler/model.ts`
- Modify: `src/services/tauri/failover.ts` (`create(repositoryId, prompt, provider?)`), `src/features/home/HomeConsole.tsx`
- Test: `src/features/home/HomeConsole.test.tsx`, `src/features/scheduler/model.test.ts`

**Interfaces:**
- Produces (`schedule.ts`): Rust 모델과 동일한 TS 타입 `Agent`, `ScheduleKind`, `Schedule`, `ScheduleInput`, `ScheduledTask`, `ScheduledTaskExecution`, `ExecutionStatus`, `ScheduleList`; `scheduleApi = { list, create, update, setEnabled, remove, runNow, resolveMissed, executions, preview }` (`invoke('schedule_*', { … })`, 인자명 camelCase: `input`, `id`, `enabled`, `executionId`, `run`, `schedule`).
- Produces (`useSchedules.ts`): `useSchedules(): ScheduleList | undefined` — 최초 `scheduleApi.list()`, `listen('schedule:updated')`로 갱신(Zustand 단일 스토어, `useManagedTasks.ts`의 listen 패턴).
- Produces (`model.ts`): `describeSchedule(s: Schedule): string` (예: "매일 07:00", "평일 09:30", "매주 일·수 07:00", "cron 0 9 * * 1-5", "2026-12-03 07:00 한 번"), `formatRunAt(ms: number, timezone: string): string`(`Intl.DateTimeFormat('ko-KR', {timeZone, dateStyle:'medium', timeStyle:'short'})`), `executionLabel(status): string`, `systemTimezone(): string`.
- HomeConsole: Agent 모드에서 저장소 select 옆에 `<select aria-label="실행할 Agent">` 옵션 `auto`(Auto Agent)/`claude`/`codex`/`cursor`, localStorage 키 `flowdeck-home-console-agent`, title 툴팁 "지정한 Agent는 자동 전환하지 않습니다"(auto 제외). `startAgent`가 `failoverApi.create(repositoryId, text, agent === 'auto' ? undefined : agent)` 호출.

- [ ] **Step 1: 실패하는 테스트 작성**

```tsx
it('passes the selected agent to an immediate request', async () => {
  // settings enabled; select 'codex'; type 'fix'; Enter → mocks.create toHaveBeenCalledWith('r1', 'fix', 'codex')
})
it('keeps auto agent as failover default', async () => { /* create toHaveBeenCalledWith('r1','fix', undefined) */ })
```
```ts
it('describes each schedule kind', () => { /* 위 예시 문자열 5개 */ })
```

- [ ] **Step 2: 실패 확인** — `pnpm vitest run src/features/home src/features/scheduler` / FAIL
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인** — `pnpm vitest run src/features/home src/features/scheduler && pnpm typecheck` / PASS
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src`

---

### Task 7: 예약 Popover

**Files:**
- Create: `src/features/scheduler/SchedulePopover.tsx`, `src/features/scheduler/scheduler.css`
- Modify: `src/features/home/HomeConsole.tsx` (Agent 모드에서 전송 버튼 앞 `CalendarClock` 버튼 `aria-label="예약 실행"`)
- Test: `src/features/scheduler/SchedulePopover.test.tsx`

**Interfaces:**
- Consumes: Task 6 `scheduleApi`, `model.ts`.
- Produces: `SchedulePopover(props: { repository: Repository; agent: Agent; prompt: string; initial?: ScheduledTask; onClose(): void; onSaved(task: ScheduledTask): void; onError(message: string): void })` — `initial`이 있으면 수정 모드(`scheduleApi.update`), 제목·프롬프트 입력은 수정 모드에서만 표시(등록 모드는 입력창 프롬프트 사용, 제목 입력은 선택).
  - 단계 1 "일정": 실행 방식 radio(한 번/매일/평일/매주/사용자 지정), `input type=date`(기본 오늘), `input type=time`(기본 다음 정시), 매주=요일 토글 7개(`aria-pressed`), 사용자 지정=cron 텍스트. 고급(`<details>`): 누락 처리(확인 후 실행/재실행 시 실행/건너뛰기), 중복 실행(건너뛰기/대기열), 최대 실행 시간(분), 시간대(텍스트, 기본 `systemTimezone()`).
  - 단계 2 "확인": `scheduleApi.preview(schedule)` 결과 3개, 저장소·Agent·제목 요약, 안내 문구 "Flowdeck이 실행 중일 때만 예약이 실행됩니다. 앱이 종료되었거나 컴퓨터가 잠자기 상태면 누락 처리 정책을 따릅니다." → "예약 등록"/"저장". preview 오류는 단계 1에 머물며 `role="alert"`로 표시.
  - 등록 성공 시 입력창 프롬프트를 비운다(HomeConsole의 `setPrompt('')`).
  - 프롬프트가 비어 있으면 CalendarClock 버튼 비활성.

- [ ] **Step 1: 실패하는 테스트 작성**

```tsx
it('builds a weekly schedule and confirms before creating', async () => {
  // 매주 선택, 일·수 토글, 07:00 → "다음" → preview 호출 인자 kind 'weekly', weekdays [0,3], timeOfDay '07:00', timezone 시스템
  // 확인 화면에 안내 문구와 preview 시각 3개 → "예약 등록" → create 인자 agent/prompt/repositoryId/missedRunPolicy 'confirm'/overlapPolicy 'skip'
})
it('shows backend validation errors without leaving the schedule step', async () => { /* preview reject '최소 15분' → alert, create 미호출 */ })
it('edits an existing schedule with update', async () => {})
```

- [ ] **Step 2: 실패 확인** — `pnpm vitest run src/features/scheduler` / FAIL
- [ ] **Step 3: 구현** (`home.css` 토큰 재사용, Popover는 composer 위 absolute, Esc·바깥 클릭 닫기)
- [ ] **Step 4: 통과 확인** — `pnpm vitest run src/features/scheduler src/features/home && pnpm typecheck` / PASS
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src`

---

### Task 8: Scheduled Tasks 목록과 실행 기록

**Files:**
- Create: `src/features/scheduler/ScheduledTasks.tsx`
- Modify: `src/features/home/HomeDashboard.tsx` (개요 상단 섹션으로 렌더, 기존 `onOpen` 전달), `src/features/scheduler/scheduler.css`
- Test: `src/features/scheduler/ScheduledTasks.test.tsx`

**Interfaces:**
- Consumes: `useSchedules`, `scheduleApi`, `SchedulePopover`(수정), `ProviderIcon`/`ProviderLabel`, `describeSchedule`, `formatRunAt`, `executionLabel`.
- Produces: `ScheduledTasks(props: { repositories: Repository[]; onOpen: OpenAgent; onError(message: string): void })`
  - 예약이 0개면 `null`.
  - `<section aria-label="예약 작업">` 행: 제목, 저장소 이름, Agent(auto면 "Auto Agent"), 다음 실행(`formatRunAt`, 없으면 "예정 없음"), `describeSchedule` 배지, 마지막 결과 배지(`executionLabel`), 활성 스위치(`role="switch"`, `aria-checked`).
  - 행 액션 버튼(아이콘 + aria-label): "지금 실행"(`runNow`), "수정"(Popover), "일시 중지"/"활성화"(`setEnabled`), "삭제"(`window.confirm` 대신 기존 확인 대화상자 패턴 — `GitActionDialog` 계열이 있으면 재사용, 없으면 인라인 확인 버튼 2단계), "실행 기록"(펼침, `scheduleApi.executions`).
  - 최근 실행이 `awaiting_confirmation`이면 "놓친 일정 실행"/"건너뛰기" 버튼(`resolveMissed(executionId, true|false)`).
  - 최근 실행이 `skipped`이고 error가 "이전 실행이 아직 끝나지 않음"이면 "이전 실행 확인 필요" 배지.
  - 실행 기록 행: 예정/시작/종료 시각, Agent 전환 이력(`providers`를 "Claude → Codex"), 상태·오류, 변경 파일 수(펼치면 목록), "작업 열기"(`onOpen(repositoryId, managedTaskId, 'managed')`, `taskRemoved`거나 id 없으면 비활성).

- [ ] **Step 1: 실패하는 테스트 작성**

```tsx
it('renders nothing without schedules', () => {})
it('shows next run, agent, recurrence and last result', () => {})
it('pauses, resumes, runs now and deletes after confirmation', async () => {})
it('resolves a missed run from the row', async () => {})
it('lists execution history with agent switches and disables removed tasks', async () => {})
```

- [ ] **Step 2: 실패 확인** — `pnpm vitest run src/features/scheduler` / FAIL
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인** — `pnpm vitest run && pnpm typecheck` / PASS (HomeDashboard 기존 테스트 포함)
- [ ] **Step 5: 변경 범위 확인** — `git diff --stat -- src`

---

### Task 9: 문서·전체 검증·수동 검수

**Files:**
- Create: `docs/task-scheduler/architecture.md` (구조도, 상태 전이, 저장 형식, IPC/이벤트), `docs/task-scheduler/limitations.md`

`limitations.md` 필수 항목: Checkpoint 미구현(후속), 앱 종료·절전 중 미실행(트레이·launchd·Windows Task Scheduler 후속), 절전 복귀 후 최대 5분 지연, 질문·승인 대기는 실행 시간 제한 미적용, 직접 지정 Agent는 Failover 없음, Agent CLI가 자체 권한으로 수행하는 Commit/Push는 기존 Auto Agent와 같은 한계, cron 기본 문법만 지원, 실제 CLI 실행·사용량 제한 Failover는 사용자 로그인 환경에서 수동 검수 필요, 구현 중 발견한 문제와 해결 방식.

- [ ] **Step 1: 전체 검증** — Run: `pnpm typecheck && pnpm test && pnpm build && (cd src-tauri && cargo test)` / Expected: 모두 성공
- [ ] **Step 2: 수동 검수 절차를 `limitations.md`에 기록** — `pnpm tauri dev`에서: 2분 뒤 1회 예약 실행 확인, 매일 예약 등록 후 앱 재시작 시 복원, 예약 시각 지난 뒤 재시작 → 확인 대기 표시, 같은 Worktree에 Agent 터미널 실행 중 예약 → 대기 후 실패 기록, Claude/Codex/Cursor/Auto 각 1회
- [ ] **Step 3: 변경 범위 확인** — `git status --short` (커밋하지 않음)
