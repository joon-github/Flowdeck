# Task Scheduler 설계

작성일: 2026-12-02 · 원 요구사항: 사용자 제공 명세 「GitWorkspace — Task Scheduler 기능 개발」

## 1. 의도

홈 화면에서 Auto Agent에게 즉시 요청하던 흐름을 확장해, 사용자가 지정한 시각에 한 번 또는 반복적으로 Agent 작업을 실행한다. 실행 엔진은 새로 만들지 않고 기존 `orchestration::Manager`(Managed Task, Handoff, Auto Failover, 질문·권한 요청)를 그대로 사용한다. Scheduler는 "언제, 어떤 조건에서 Manager에 작업을 맡길지"만 결정하고, 결과를 실행 기록으로 남긴다.

## 2. 목표 / 비목표 / 반목표

목표
- 즉시, 1회(날짜·시각), 매일, 평일, 매주(요일 선택), 사용자 지정(cron) 일정
- 대상 Agent: Claude Code, Codex, Cursor CLI, Auto Agent(Failover)
- 앱 실행 중 예약 실행, 앱 재실행 후 복원, 누락 일정 정책, 중복 실행 방지
- 홈 "예약" 탭(목록, 편집기, 상세, 실행 기록)과 홈 입력창의 예약 연결

비목표 (MVP 제외, 문서화)
- Agent Checkpoint 연동: 현재 코드에 Checkpoint 기능이 없다. 데이터 모델에 연결 필드 자리만 두지 않고(YAGNI) `limitations.md`에 후속 과제로 기록한다.
- 시스템 트레이 / 앱 종료 후 실행 / OS 수준 예약(launchd, Windows Task Scheduler)
- 이벤트 기반 Trigger, Multi-Repository Task

반목표 (기술적으로 동작해도 실패로 본다)
- 권한 요청 자동 승인, Sandbox 우회, 사용자 승인 없는 Commit/Push/Merge
- 사용자의 실행 중 작업 종료, Git 변경사항 삭제
- 실제 결과를 확인하지 못한 실행을 "완료"로 표시
- 누락된 반복 일정을 몰아서 여러 번 실행
- React 타이머로 실행 판단, 짧은 주기 무조건 Polling

## 3. 제약

- 기존 구조 유지: UI `src/features`, IPC 계약 `src/services/tauri`, 네이티브 `src-tauri/src`. IPC 입력은 Rust에서 검증한다.
- 기존 Manager 제약 재사용: 프로젝트별 Auto Agent 허용(`Settings::enabled_for`), 같은 Worktree 동시 실행 차단(`Manager::start`, `terminals.has_agent_in`), 요청당 시도 6회·전환 2회, 작업 최대 128개, 요청 12KB·민감정보 차단(`store::requirements`).
- 시간 값은 기존 관례대로 Unix epoch 밀리초(`repository::timestamp()`).
- 작업 트리에 커밋되지 않은 다른 기능(agent-review, review-delivery)이 있다. 그 변경은 보존하고 그 위에서 작업하며, 커밋·푸시하지 않는다.

## 4. 접근 방식

검토한 방식
1. **단일 Scheduler 태스크 (채택)**: Tokio 태스크 하나가 활성 예약 중 가장 이른 `nextRunAt`까지 잠들고, 예약 변경 시 `Notify`로 깨워 재설정한다. 한 번의 대기는 최대 5분으로 제한하고 깨어날 때마다 벽시계로 재판단한다(Tokio 타이머는 단조 시계라 절전·시간 변경 시 어긋날 수 있음). 활성 예약이 없으면 무기한 대기한다.
2. 예약별 타이머 태스크: 취소·재설정·시간 변경·중복 방지를 태스크마다 맞춰야 하고 이점이 없다.
3. 고정 주기 Polling: 명세가 금지한다.

사용자 결정: 범위는 Checkpoint 제외 Phase 1~4 전체, 방식은 1번, 예약 실행마다 새 Managed Task를 만들고 예약별 종료 작업 최근 10개만 보존.
내 결정(사용자가 위임): 시간대는 `chrono-tz`를 추가해 예약별 IANA 시간대를 저장한다. 기본값은 프런트가 `Intl.DateTimeFormat().resolvedOptions().timeZone`으로 얻은 시스템 시간대다.

## 5. 구조

```text
React (예약 폼, 목록, 기록)  ── invoke/listen ──┐
                                                ▼
commands/schedule.rs (IPC 검증, 등록 저장소 확인)
                                                ▼
scheduler::Scheduler  (src-tauri/src/scheduler/)
  ├─ store.rs     schedules.json 로드/원자적 저장
  ├─ timing.rs    다음 실행 시각 계산 (once/daily/weekdays/weekly/cron, 시간대, DST)
  ├─ cron.rs      5필드 cron 파서
  ├─ dispatch.rs  사전 검증 → Manager::create_with_provider → Manager::start
  └─ mod.rs       타이머 루프, 상태 전이, 이벤트 발행
                                                ▼
orchestration::Manager (기존)  ── 작업 상태 변경 훅 ──▶ Scheduler::observe(task)
```

- Scheduler는 Tauri 관리 상태로 등록한다. `Manager`와 같은 `auto-agent` 디렉터리에 `schedules.json`을 둔다. 디렉터리의 `journal.lock`을 Manager가 이미 쥐고 있으므로 단일 프로세스가 보장되고, Scheduler는 Manager가 열린 경우에만 시작한다.
- Manager → Scheduler 훅: `emit_task`에서 `app.try_state::<Scheduler>()`가 있으면 `observe(&task)`를 호출한다(`emit_task`는 모두 Manager 락 해제 후 호출됨을 확인함). `observe`는 실행 기록 상태만 갱신하고 루프의 `Notify`를 깨울 뿐, Manager를 호출하지 않는다(재진입·교착 방지). 큐 실행 등 모든 디스패치는 루프 태스크에서만 일어나며, 디스패치 전 `manager.reserves`로 job 제거를 확인한다(종료 상태는 `drive` 안의 `change()`에서 job 제거 전에 먼저 emit되기 때문).
- `emit_task`가 다루지 않는 변경(`Manager::open`의 재시작 Paused 전환, `shutdown`, `delete`, `sweep`)은 **대조(reconcile)**로 보완한다: Scheduler 시작 시와 루프가 깨어날 때마다 미종료 실행(`running`/`awaiting_user`/`pending`)을 Manager 작업(`Manager::task` 조회 추가)과 대조한다.

## 6. 데이터 모델 (Rust, serde camelCase)

```rust
struct ScheduledTask {
    id: String,                 // UUID
    title: String,              // 1..=80자, 비면 프롬프트에서 생성(prompt_title 재사용)
    prompt: String,             // store::requirements와 같은 검증(12KB, 민감정보)
    repository_id: String,
    worktree_path: PathBuf,     // 등록 시점 저장소 root_path, 실행 시 재검증
    agent: Agent,               // claude | codex | cursor | auto
    schedule: Schedule,
    enabled: bool,
    missed_run_policy: MissedRunPolicy,   // skip | run-on-startup | confirm (기본 confirm)
    overlap_policy: OverlapPolicy,        // skip | queue (기본 skip)
    max_runtime_minutes: u32,             // 5..=720, 기본 120
    next_run_at: Option<u64>,
    last_run_at: Option<u64>,
    last_scheduled_at: Option<u64>,       // 마지막으로 처리(실행/건너뜀/확인대기)한 예정 시각 — 중복 방지 기준
    missed_count: u32,                    // 누적 누락 횟수
    created_at: u64, updated_at: u64,
}

struct Schedule {
    kind: ScheduleKind,          // once | daily | weekdays | weekly | custom
    timezone: String,            // IANA, chrono-tz로 검증
    start_date: String,          // "YYYY-MM-DD" (예약 시간대 기준, UI 입력값 보존)
    start_at: u64,               // 백엔드가 start_date(+once는 time_of_day)와 시간대로 계산. once: 실행 시각 / 반복: 이 시각 이전 미실행
    time_of_day: Option<String>, // "HH:MM" (once/daily/weekdays/weekly 필수)
    weekdays: Vec<u8>,           // weekly 필수, 0=일..6=토
    cron: Option<String>,        // custom 필수
}

struct ScheduledTaskExecution {
    id: String,                  // UUID
    scheduled_task_id: String,
    managed_task_id: Option<String>,
    scheduled_at: u64,
    started_at: Option<u64>,
    completed_at: Option<u64>,
    status: ExecutionStatus,     // pending | awaiting_confirmation | running | awaiting_user
                                 // | completed | failed | skipped | cancelled
    trigger: Trigger,            // schedule | manual | missed
    providers: Vec<Provider>,    // Managed Task attempts에서 수집한 Agent 전환 이력
    changed_files: Vec<String>,  // 완료 시점 기준, 최대 200개
    base_head: Option<String>,   // 실행 시작 시 HEAD
    error: Option<String>,
}
```

- 명세 모델 대비 확장: `awaiting_confirmation`(Confirm 정책 대기), `trigger`, `last_scheduled_at`, `missed_count`, `max_runtime_minutes`, `providers`, `changed_files`, `base_head`.
- 저장 파일: `{ schedules: [...], executions: [...] }`. 예약 최대 64개, 예약당 실행 기록 최근 50개 유지(초과 시 오래된 종료 기록부터 제거).
- Managed Task 상태 → 실행 상태 매핑
  - Running / SwitchingAgent / PreparingContext / StoppingAgent / LimitDetected → `running`
  - AwaitingUser / Paused / WaitingForQuota → `awaiting_user` (컨텍스트 보존, 사용자 안내)
  - Completed → `completed`, Failed → `failed`, Cancelled → `cancelled`
  - Idle(생성 후 `start` 실패) → `failed` + start 오류
  - 미종료 실행의 Managed Task가 사라졌으면 → `cancelled` + "연결된 작업 기록이 삭제됨"
  - **종료 상태(completed/failed/cancelled/skipped)는 고정한다.** 이후 사용자의 재개·후속 턴·작업 삭제(`sweep` 포함)는 기록을 바꾸지 않는다. `changed_files`·`providers`는 종료 상태로 처음 전이할 때 한 번 기록한다.
  - 앱 재시작 시 Manager가 Paused로 바꾼 작업은 `awaiting_user`로 남는다(재개 가능). 완료로 추정하지 않는다.
- "이전 실행 종료" 판정: 마지막 실행이 `running` 또는 `awaiting_user`이면 미종료로 본다(재시작 후 Paused 포함 — 안전 기본값). 이 이유로 일정이 처음 `skipped`될 때 한 번 OS 알림을 보내고, 목록 행에 "이전 실행 확인 필요" 배지를 표시한다.

## 7. 일정 계산 (`timing.rs`)

- 다음 실행 시각은 항상 "현재 시각 이후, `start_at` 이상, `last_scheduled_at` 초과"인 가장 이른 발생 시각을 예약 정의에서 새로 계산한다. 증분 계산하지 않으므로 시간 변경·시간대 DB 차이에도 일관된다.
- 계산은 예약의 IANA 시간대 로컬 시각 기준. DST로 존재하지 않는 시각은 그 다음 유효 시각으로 밀고, 중복되는 시각은 이른 쪽을 사용한다.
- once: `start_at`. 실행(또는 건너뜀) 후 `next_run_at = None`, `enabled`는 유지하되 더는 실행하지 않는다.
- custom(cron): 5필드(분 시 일 월 요일), `*`, 숫자, 범위 `a-b`, 목록 `,`, 간격 `/n` 지원. 이름(MON 등)과 `L`/`#` 등 확장은 미지원. 일·요일 필드는 cron 관례대로 둘 다 지정되면 OR. 최소 간격 15분 미만이 되는 표현식은 거부한다(무한·과도 반복 방지 — 다음 두 발생 시각 간격을 확인). 다음 발생 탐색은 최대 366일 범위로 제한하고 없으면 오류.

## 8. Scheduler 루프와 상태 전이

```text
loop:
  now = 벽시계
  due = enabled && next_run_at <= now 인 예약들
  각 due 예약 처리(아래) → next_run_at 재계산 → 저장 → 이벤트 발행
  wait = min(가장 이른 next_run_at - now, 5분); 활성 예약이 없으면 무기한
  select! { sleep(wait), notify.notified() }
```

due 예약 처리
1. 예정 시각 `s`가 `last_scheduled_at` 이하이면 무시(중복 방지). 처리 직전 `last_scheduled_at = s`를 먼저 저장한다 → 앱 재실행·크래시 후에도 같은 예정 시각을 다시 실행하지 않는다.
2. 누락 판정: `now - s > 2분`이면 누락으로 본다(앱 종료, 절전, 시간 변경). 누락 시 지나간 발생 횟수를 세어 `missed_count`에 더하고, 가장 최근 한 건만 정책에 따라 처리한다.
   - skip: `skipped` 기록(error: "앱이 실행 중이 아니어서 건너뜀, N회 누락").
   - run-on-startup: 최근 한 건을 `trigger: missed`로 실행 시도.
   - confirm: `awaiting_confirmation` 기록 + OS 알림. 사용자가 "실행" 또는 "건너뛰기"를 누를 때까지 대기. 확인 대기 중 같은 예약의 다음 일정이 오면 기존 확인 대기 기록을 `skipped`로 바꾸고 새 일정만 처리한다.
3. 사전 검증(§9) 실패 시
   - 이전 실행 미종료: overlap skip → `skipped`; overlap queue → `pending`으로 대기하고 이전 실행 종료 시(`observe`) 즉시 실행. 큐는 예약당 1건만 유지(추가로 오면 `skipped`).
   - Worktree 사용 중 / 동시 실행 한도: `pending`으로 대기, 해당 조건이 풀리는 `observe` 시점 또는 최대 5분 루프에서 재검사. 대기 시작 후 30분이 지나면 `failed`("실행 조건이 충족되지 않음: …").
   - 그 외(저장소 없음, Auto Agent 비허용, Agent 미인증·미설치, 사용량 소진(직접 지정 Agent)) → `failed` + 이유 + OS 알림.
4. 검증 통과 → §10 실행.

실행 시간 제한: 실행 기록이 `running`(Manager job이 살아 있음)인 누적 시간이 아니라 `started_at`부터의 경과 시간이 `max_runtime_minutes`를 넘고 아직 job이 살아 있으면 `Manager::stop(Stop::Pause)`로 일시 중지하고 `failed`("실행 시간 제한 초과, 작업은 일시 중지되어 재개 가능")로 고정한다. `awaiting_user`(AwaitingUser·WaitingForQuota·Paused)는 job이 없어 Agent가 자원을 쓰지 않으므로 제한하지 않는다. 한 번이라도 `awaiting_user`를 거친 실행은 사용자가 재개한 작업이므로 이후 실행 시간 제한을 영구히 면제한다(`limit_waived`, 구현 중 결정 — 재개 직후 다시 일시 중지되는 문제 방지). Pause는 Git 변경을 보존한다. 루프 대기 시간 계산에 실행 중 기록의 제한 시각도 포함한다.

재시도: Agent 실패는 Manager의 Failover(최대 6시도·2전환)가 담당하므로 Scheduler는 추가 재시도하지 않는다. 사전 검증 대기(3번)만 30분 한도로 재검사한다.

전체 동시 실행 한도: Scheduler가 시작한 실행 중 `running` 상태는 최대 2개(상수). 사용자의 수동 Auto Agent 실행은 제한하지 않는다.

## 9. 실행 전 검증 (`dispatch.rs`)

순서대로 확인하고 처음 실패한 이유를 기록한다.
1. 예약 활성화 여부(수동 "즉시 실행"은 비활성 예약도 허용)
2. 저장소 등록 여부(`Workspace::repository`), `worktree_path`가 현재 저장소 root_path와 같고 디렉터리가 존재
3. Git 상태: HEAD 조회 가능, merge/rebase/cherry-pick 진행 중이 아님. 변경사항이 있는 작업 트리는 허용하되 `base_head`와 함께 기록(기존 Auto Agent와 동일 동작)
4. 같은 Worktree의 Agent: `terminals.has_agent_in`, `manager.reserves`
5. 이전 실행 종료 여부(overlap 정책)
6. 동시 실행 한도
7. Auto Agent 정책: `settings.enabled_for(repo)`; 지정 Agent는 `enabled_providers` 포함
8. 지정 Agent의 최근 Usage 상태가 AuthenticationRequired / Unavailable / Exhausted이면 실패. Auto는 Manager의 `choose`에 맡긴다(전부 불가 시 Manager가 WaitingForQuota → `awaiting_user`).

## 10. 실행 (`dispatch.rs`)

- `manager.create_with_provider(app, repo, path, Some(prompt), provider)` 후 `manager.start(..., Launch::default(), None, vec![])`.
  - agent = auto → provider None → 기존 Auto Failover(설정의 우선순위·전달 동의·Mode 적용).
  - agent = claude/codex/cursor → provider 지정 → 기존 동작대로 `auto_failover_enabled = false`.
- 실행 기록 `running`, `managed_task_id`, `started_at`, `base_head` 저장. Managed Task 제목은 기존대로 프롬프트에서 생성된다.
- **Managed Task 보존(사용자 결정)**: 실행마다 새 Managed Task를 만든다(실행 간 대화 맥락 분리). Manager 작업 한도 128개 소진을 막기 위해, 실행 기록이 종료 상태로 고정될 때 해당 예약이 만든 Managed Task 중 종료 상태(Completed/Failed/Cancelled)이고 job이 없는 것을 최근 10개만 남기고 오래된 것부터 `Manager::delete`로 제거한다. AwaitingUser·Paused·WaitingForQuota 작업은 지우지 않는다. 지워진 작업의 실행 기록은 상태·변경 파일·Agent 이력을 유지하고 `managed_task_id`가 가리키는 작업이 없으면 UI의 "작업 열기"를 비활성화한다.
- 이후 상태는 `observe`로만 갱신. 종료 상태 도달 시 `providers`(attempts의 provider 순서, 연속 중복 제거)와 `changed_files`(`git status --porcelain` 경로 + `base_head..HEAD` 변경 파일, 합집합, 최대 200)를 기록한다. 실패해도 실행 상태는 그대로 둔다.
- 질문·권한 요청은 기존 홈 화면 Waiting 목록과 `task:approvals` 경로가 그대로 처리한다. 자동 승인 없음.
- 완료 후 Scheduler가 다른 Agent를 실행하지 않는다.

## 11. IPC

| command | 입력 | 동작 |
|---|---|---|
| `schedule_list` | – | 예약 + 예약별 최근 실행 1건 |
| `schedule_create` | 예약 입력 | 검증, 저장, 다음 시각 계산, 루프 깨움. `schedule.kind`가 `now`로 오지 않는다(즉시 실행은 기존 create 경로) |
| `schedule_update` | id + 입력 | 수정 시 `next_run_at` 재계산, 진행 중 실행에는 영향 없음 |
| `schedule_set_enabled` | id, enabled | 비활성화 시 대기(`pending`/`awaiting_confirmation`) 기록은 `cancelled` |
| `schedule_delete` | id | 예약과 기록 제거. 실행 중 Managed Task는 종료하지 않고 남긴다 |

저장소 제거: 실행 전 검증에서 저장소가 없으면 해당 예약을 `failed` 기록 + 알림 1회 후 **비활성화**한다(반복 실패 알림 방지).
| `schedule_run_now` | id | trigger manual, 동일 사전 검증. 이전 실행이 미종료(overlap skip)이거나 대기 실행이 있으면 기록 없이 오류로 거부 |
| `schedule_resolve_missed` | executionId, run: bool | Confirm 정책 응답 |
| `schedule_executions` | id | 실행 기록 목록 |
| `schedule_preview` | Schedule | 검증 + 다음 실행 시각 최대 3개 |

이벤트: `schedule:updated`(예약 목록 전체 스냅샷 — 예약 수가 작아 단순함 우선). 입력 검증은 모두 Rust에서 수행한다.

기존 `failover_create_task`에 선택 인자 `provider`를 추가해 홈 입력창의 즉시 실행에도 Agent 선택을 적용한다(`create_with_provider` 사용, 기존 호출은 None으로 동일 동작). Agent를 직접 지정하면 기존 정책대로 그 작업의 자동 Failover가 꺼진다 — 선택 UI에 "지정 Agent는 자동 전환하지 않음" 툴팁으로 안내한다.

## 12. UI

사용자 결정(2026-12-02 후속): 예약은 홈의 **"예약" 탭**에서 진행한다. 개요 탭의 목록과 입력창 Popover는 없앴다.

홈 입력창(`HomeConsole`, Agent 모드에서만)
- Agent 선택: 저장소 select 옆에 `Auto · Claude · Codex · Cursor` select. 즉시 실행과 예약 모두에 적용, 선택값은 localStorage 편의 저장.
- 전송 버튼 옆 `CalendarClock` 버튼 → 입력 중인 저장소·Agent·요청을 넘겨 예약 탭의 새 예약 편집기를 연다.

홈 "예약" 탭(`ScheduleTab`)
- 탭 이름 옆에 확인이 필요한 예약 수 배지(놓친 일정 확인, 이전 실행 미종료, 마지막 실행 실패).
- 넓은 화면: 왼쪽 예약 목록(활성·다음 실행 순, 상태 점·반복 설명·다음 실행 상대 시각·확인 필요 배지), 오른쪽 새 예약/수정 편집기 또는 선택한 예약 상세. 좁은 화면은 한 열로 쌓는다. 예약이 없으면 바로 새 예약 편집기를 보여 준다.
- 편집기(`ScheduleEditor`, 확인 단계 없이 한 화면)
  1. 무엇을: 저장소, 제목(선택), Agent 세그먼트(선택에 따라 자동 전환 여부 안내), "Agent에게 요청할 내용"
  2. 언제: 실행 방식 세그먼트(한 번/매일/평일/매주/cron 직접 입력), 요일 원형 토글, 날짜는 빠른 선택(오늘·내일·다음 주 월요일)+월 달력(지난 날짜 비활성), 시간은 빠른 선택(09·12·18·21시)+시/분(5분 단위) 선택, 반복 일정은 "특정 날짜부터 시작" 선택, cron은 예시 칩과 15분 안내
  3. 실행 옵션(접힘): 놓친 일정 정책(설명 포함 라디오), 이전 실행 미종료 시 동작, 최대 실행 시간, 시간대
  - 오른쪽 요약 카드: 문장형 요약, 입력이 바뀔 때마다 `schedule_preview`로 다음 실행 3회(상대 시각 포함), 백엔드 검증 오류, "앱이 켜져 있을 때만 실행" 안내, 등록/저장 버튼(필수 입력·검증 오류 시 비활성)
- 상세: 제목·반복·저장소·Agent, 활성 스위치, 지금 실행·수정·일시 중지/활성화·삭제(인라인 확인), 놓친 일정 배너(실행/건너뛰기), 이전 실행 확인 배너, 다음 실행·마지막 결과·놓친 횟수·최대 실행 시간, 요청 내용, 실행 기록(상태 색 구분, 직접 실행/놓친 일정 표시, Agent 전환 이력, 오류, 변경 파일, "작업 열기")

## 13. 알림

`monitor::notify` 재사용(`pub(crate)`로 공개 범위 확장)(앱 포커스 시 생략, 민감정보 마스킹). 대상: 확인 필요(누락 Confirm), 실행 실패(사전 검증 실패 포함). 실행 중 질문·권한·완료 알림은 기존 Manager 알림이 담당한다. 설정 `notifications.completion`이 꺼져 있으면 Scheduler 알림도 끈다(신규 설정 추가 없음).

## 14. 보안·비용

별도 API Key 없음, 기존 CLI 로그인 사용. 권한 승인·Sandbox 정책은 Manager 경로 그대로. 등록 저장소 범위만 허용. Agent 간 데이터 전달은 기존 `transfers` 동의 정책 적용. Scheduler 자체는 Commit/Push/Merge를 하지 않는다(Agent CLI가 자체 권한 정책으로 수행하는 명령은 기존 Auto Agent와 동일한 한계 — limitations에 명시). 무한 반복 방지: cron 최소 15분 간격, 실행 시간 제한, overlap 정책, 큐 1건.

## 15. 문서·검증

- `docs/task-scheduler/architecture.md`, `docs/task-scheduler/limitations.md`(문제·해결·한계, Checkpoint 미구현, 앱 종료 시 미실행, 절전 감지 최대 5분 지연 등)
- Rust 테스트: timing(각 종류, 시간대, DST, cron 파싱·최소 간격), 누락 정책, 중복 방지(`last_scheduled_at`, 재시작), overlap skip/queue, 상태 매핑, 저장 원자성. 실제 Agent 실행 대신 기존 orchestration 테스트처럼 임시 저장소와 테스트 더블을 사용한다.
- 프런트 테스트: 예약 탭 편집기(실시간 미리보기, 날짜·시간 선택, 검증), 상세 액션, 입력창 연결.
- `pnpm typecheck`/테스트/빌드, `cargo test`.
- 실제 CLI 실행 검증(Claude/Codex/Cursor, 사용량 제한 후 Failover)은 사용자의 로그인 환경이 필요하므로 자동 테스트로 대체할 수 없는 항목을 limitations에 수동 검수 절차로 기록한다.

## 16. 빌더에게 맡기는 부분

- 모듈 내부 함수 분할, 테스트 더블 형태
- 예약 탭의 세부 스타일(기존 토큰 재사용)
- 상대 시각 표기 형식
