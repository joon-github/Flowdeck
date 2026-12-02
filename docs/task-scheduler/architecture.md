# Task Scheduler 아키텍처

홈 화면에서 Auto Agent에 즉시 보내던 요청을 지정한 시각에 한 번 또는 반복해서 실행한다. 실행 엔진은 새로 만들지 않는다. Scheduler는 언제, 어떤 조건에서 `orchestration::Manager`에 작업을 맡길지만 결정하고 결과를 실행 기록으로 남긴다. Handoff, Auto Failover, 질문·권한 요청은 기존 Manager 경로를 그대로 쓴다.

## 구성

```text
React (홈 예약 탭: 목록, 편집기, 기록) ── invoke/listen ──┐
                                                    ▼
commands/schedule.rs   IPC 입력 검증, 등록 저장소 확인
                                                    ▼
scheduler::Scheduler   src-tauri/src/scheduler/
  ├─ model.rs     예약·실행 기록 타입과 입력 검증
  ├─ cron.rs      5필드 cron 파서
  ├─ timing.rs    다음 실행 시각 계산, 미리보기, 누락 횟수 계산
  ├─ engine.rs    상태 전이(Book): 누락 정책, 중복 방지, overlap, 대기, 시간 제한
  ├─ dispatch.rs  실행 전 검증(gate)과 Manager 실행(launch)
  ├─ store.rs     schedules.json 로드와 원자적 저장
  └─ mod.rs       Tokio 루프, observe, reconcile, 이벤트 발행
                                                    ▼
orchestration::Manager ── emit_task ──▶ Scheduler::observe(task)
```

- UI는 `src/features/scheduler`(`ScheduleTab`, `ScheduleEditor`, `DateTimePickers`, `useSchedules`, 입력창→탭 전달용 `draft`)와 홈 입력창에 있다. Tauri 계약은 `src/services/tauri/schedule.ts`에 둔다.
- Scheduler는 Tauri 관리 상태이며 Manager와 같은 `auto-agent` 디렉터리에 `schedules.json`을 저장한다. 디렉터리 잠금을 Manager가 쥐고 있으므로 단일 프로세스가 보장되고, Manager가 열린 경우에만 시작한다.
- 상태 전이는 `Book`(engine.rs)에서 일어난다. 락을 쥔 채 Manager나 Git을 호출하지 않고, 락 밖에서 호출한 뒤 결과를 `Book`에 반영한다.
- `observe`는 Manager의 `emit_task` 안에서 호출되므로 실행 기록 상태만 갱신하고 루프를 깨울 뿐 Manager를 호출하지 않는다(재진입·교착 방지). 큐 실행을 포함한 모든 디스패치는 루프 태스크에서만 일어난다.

## 타이머 루프

Tokio 태스크 하나가 다음을 반복한다.

1. `tick`: 벽시계로 due 예약 처리, 대기 중 실행 재검사, 시간 제한 초과 처리, Manager 작업과 대조(reconcile). reconcile은 미종료 실행의 상태를 맞추고, 연결된 Managed Task가 사라진 종료 기록(Manager 보존 기간 정리 포함)에 `taskRemoved`를 표시한다. 종료 기록의 상태는 바꾸지 않는다.
2. 대기 시간 계산: 활성 예약의 가장 이른 `next_run_at`, 대기 중 실행의 재검사 시각(5분), 제한이 면제되지 않은 실행 중 기록의 제한 시각 중 최소값. 최대 5분, 최소 1초로 제한한다. 대기할 대상이 없으면 `Notify`만 기다린다.
3. `select!`로 `sleep` 또는 `Notify`(예약 변경, `observe`)에서 깨어난다.

Tokio 타이머는 단조 시계라 절전·시간 변경에 어긋날 수 있으므로 한 번의 대기를 5분으로 제한하고 깨어날 때마다 벽시계로 다시 판단한다. React 타이머는 실행 판단에 쓰지 않는다.

## 실행 상태 전이

```text
due ─ 중복(s <= last_scheduled_at)이면 무시
    └ last_scheduled_at = s 저장 후
        ├ 누락(now - s > 2분): skip → skipped / run-on-startup → 실행 / confirm → awaiting_confirmation
        └ 정상 → gate(실행 전 검증)
              ├ 통과 → launch → running ⇄ awaiting_user → completed | failed | cancelled
              ├ 일시 조건(Worktree 사용 중, 동시 한도, overlap queue) → pending (최대 30분) → failed
              ├ overlap skip, pending 중복 → skipped
              └ 영구 실패(저장소 없음, 정책 비허용, 미인증 등) → failed + OS 알림
```

Managed Task 상태 매핑

| Manager 상태 | 실행 상태 |
|---|---|
| Running, SwitchingAgent, PreparingContext, StoppingAgent, LimitDetected | `running` |
| AwaitingUser, Paused, WaitingForQuota | `awaiting_user` |
| Completed / Failed / Cancelled | `completed` / `failed` / `cancelled` |
| (start 실패) | 생성된 작업을 삭제하고 `failed` + start 오류로 기록. Idle은 상태 매핑 대상이 아님 |
| 연결된 작업이 삭제됨 | `cancelled` + "연결된 작업 기록이 삭제됨" |

종료 상태(completed, failed, cancelled, skipped)는 고정한다. 이후 재개, 후속 턴, 작업 삭제는 기록을 바꾸지 않는다. `providers`와 `changed_files`는 종료 상태로 처음 전이할 때 한 번만 기록한다.

## 실행 전 검증과 실행

`gate`는 순서대로 확인하고 처음 실패한 이유를 기록한다: 예약 활성화(수동 실행은 비활성 예약도 허용), 저장소 등록과 경로 일치, Git 상태(HEAD 조회, merge/rebase/cherry-pick 진행 중 아님), 같은 Worktree의 Agent 터미널·Manager 작업, 이전 실행 종료 여부(overlap 정책), 동시 실행 한도(Scheduler가 시작한 `running` 최대 2개), 프로젝트별 Auto Agent 허용, 직접 지정 Agent의 최근 사용량 상태.

`launch`는 등록 잠금을 쥔 뒤 기록이 여전히 디스패치 가능한지와 같은 Worktree 사용 여부를 다시 확인한다. 그사이 Agent 터미널이나 Manager 작업이 생겼으면 실패로 처리하지 않고 gate의 Worktree 사용 중과 같은 규칙(`pending` 유지, `waitingSince`부터 30분 뒤 `failed`)을 적용한다. 이후 `Manager::create_with_provider`로 실행마다 새 Managed Task를 만들고 `Manager::start`를 호출한다. `auto`는 provider 없이 기존 Auto Failover를 쓰고, 직접 지정한 Agent는 자동 전환이 꺼진다. 종료 상태로 고정될 때 해당 예약이 만든 종료 Managed Task 중 최근 10개만 남기고 `Manager::delete`로 정리한다. AwaitingUser, Paused, WaitingForQuota 작업은 지우지 않는다.

시간 제한: 실행이 한 번도 사용자 응답을 기다리지 않은 동안에만 적용한다. `started_at`부터 경과 시간이 `max_runtime_minutes`를 넘고 job이 살아 있으면 `Manager::stop(Pause)`로 일시 중지하고 `failed`("실행 시간 제한 초과, 작업은 일시 중지되어 재개 가능")로 고정한다. Git 변경은 보존한다. 실행이 `awaiting_user`(AwaitingUser, Paused, WaitingForQuota)로 한 번이라도 전이하면 `limitWaived`를 저장하고 그 실행에는 이후 제한을 적용하지 않는다. 사용자가 재개했을 때 이미 지난 제한 시각 때문에 곧바로 중지되는 것을 막기 위해서다. 이 값은 재시작 후에도 유지되며, 면제된 실행은 루프 대기 시각 계산에서도 빠진다.

## 저장 형식

`schedules.json`: `{ schedules: [...], executions: [...] }`, camelCase, 시간은 Unix epoch 밀리초. 임시 파일에 쓴 뒤 교체하는 원자적 저장이다.

- 예약(`ScheduledTask`): id, title(80자 이하), prompt(12KB 이하, 민감정보 차단), repositoryId, worktreePath, agent(`claude`/`codex`/`cursor`/`auto`), schedule, enabled, missedRunPolicy(`skip`/`run-on-startup`/`confirm`, 기본 confirm), overlapPolicy(`skip`/`queue`, 기본 skip), maxRuntimeMinutes(5~720, 기본 120), nextRunAt, lastRunAt, lastScheduledAt, missedCount, createdAt, updatedAt.
- 일정(`Schedule`): kind(`once`/`daily`/`weekdays`/`weekly`/`custom`), timezone(IANA), startDate, startAt, timeOfDay, weekdays(0=일..6=토), cron.
- 실행 기록(`ScheduledTaskExecution`): id, scheduledTaskId, managedTaskId, scheduledAt, startedAt, completedAt, status, trigger(`schedule`/`manual`/`missed`), providers, changedFiles(최대 200), baseHead, waitingSince, taskRemoved, limitWaived(기본 false), error.
- 한도: 예약 64개, 예약당 실행 기록 최근 50개(오래된 종료 기록부터 제거).

`lastScheduledAt`은 처리 직전에 먼저 저장한다. 앱이 크래시하거나 재시작해도 같은 예정 시각을 다시 실행하지 않는다.

## 일정 계산

다음 실행 시각은 항상 "현재 이후, `start_at` 이상, `last_scheduled_at` 초과"인 가장 이른 발생 시각을 예약 정의에서 새로 계산한다. 증분 계산을 하지 않으므로 시간 변경과 시간대 DB 차이에도 일관된다. 계산은 예약의 IANA 시간대 로컬 시각 기준이며, DST로 존재하지 않는 시각은 다음 유효 시각으로 밀고 중복되는 시각은 이른 쪽을 쓴다.

cron은 5필드(분 시 일 월 요일), `*`, 숫자, 범위, 목록, `/n`을 지원한다. 일·요일이 모두 제한되면 OR이다. 발생 간격이 15분 미만이 되는 표현식은 거부하고, 다음 발생은 366일 범위에서만 탐색한다.

## IPC와 이벤트

| command | 동작 |
|---|---|
| `schedule_list` | 예약, 예약별 대표 실행 1건(`awaiting_confirmation` > `running`/`awaiting_user` > `pending` > 가장 최근 기록 순), 가장 최근 기록이 overlap으로 건너뛴 예약 id 목록(`overlapped`) |
| `schedule_create` / `schedule_update` | 검증, 저장, `next_run_at` 계산, 루프 깨움. `schedule.kind`로 `now`는 받지 않음 |
| `schedule_set_enabled` | 비활성화 시 `pending`/`awaiting_confirmation` 기록을 `cancelled`로 변경 |
| `schedule_delete` | 예약과 기록 제거. 실행 중인 Managed Task는 종료하지 않음 |
| `schedule_run_now` | trigger `manual`, 동일 검증. 이전 실행이 끝나지 않았거나(overlap skip) 대기 중인 실행이 있으면 기록을 남기지 않고 오류를 반환 |
| `schedule_resolve_missed` | 누락 확인 응답(실행/건너뛰기) |
| `schedule_executions` | 예약의 실행 기록 |
| `schedule_preview` | 검증과 다음 실행 시각 최대 3개 |

이벤트는 `schedule:updated` 하나이며 예약 목록 전체 스냅샷을 보낸다. `failover_create_task`에는 선택 인자 `provider`가 추가되어 홈 입력창의 즉시 실행에도 Agent 선택이 적용된다. 입력 검증은 모두 Rust에서 수행한다.

## UI

- 홈 입력창(Agent 모드): `Auto · Claude · Codex · Cursor` 선택과 예약 버튼. 예약 버튼은 입력 중인 저장소·Agent·요청을 넘겨 홈 "예약" 탭의 새 예약 편집기를 연다.
- 홈 "예약" 탭: 왼쪽 목록과 오른쪽 편집기/상세 두 칸 구성(좁으면 한 열). 편집기는 무엇을·언제·실행 옵션 세 단계와 실시간 요약 카드(다음 실행 3회, 검증 오류)로 확인 단계 없이 등록한다. 날짜는 빠른 선택과 월 달력, 시간은 빠른 선택과 시/분 선택으로 고른다. 상세에서 지금 실행, 수정, 일시 중지/활성화, 삭제(확인), 놓친 일정 실행/건너뛰기, 실행 기록을 처리한다. 탭에는 확인이 필요한 예약 수 배지를 표시한다. 저장소가 없으면 수정은 막는다.
- 실행 기록: 예정·실제 시각, Agent 전환 이력, 상태·오류, 변경 파일, "작업 열기".

## 알림

`monitor::notify`를 재사용한다. 대상은 누락 Confirm 확인 필요, 이전 실행 미종료로 처음 건너뜀, 실행 실패다. 실행 중 질문·권한·완료 알림은 기존 Manager가 담당한다. `notifications.completion`이 꺼져 있으면 Scheduler 알림도 끈다.

## 저장소 없는 예약 (예약 작업 공간)

- 편집기의 저장소 목록 끝에 "저장소 없음 (예약 작업 공간)"이 있다. 처음 등록할 때 `schedule_workspace_prepare`가 앱 데이터 폴더의 `scheduled-workspace`를 만들고 Git 저장소로 초기화(README 초기 커밋)한 뒤, 프런트가 일반 프로젝트처럼 등록하고 이름을 "예약 작업 공간"으로 바꾼다. 이미 등록돼 있으면 `schedule_workspace_path`로 찾아 같은 항목으로만 보여 준다.
- 기존 Auto Agent 경로를 그대로 쓰므로 질문·권한 응답, Agent 전환, 변경 파일 기록, "작업 열기"가 일반 저장소와 같다.
- 실행 시 `dispatch::launch`가 프롬프트 앞에 "결과물은 `<제목-예약ID 8자리>/` 폴더 안에만 저장"하라는 지시를 붙인다. 저장되는 예약의 프롬프트는 바뀌지 않는다.
