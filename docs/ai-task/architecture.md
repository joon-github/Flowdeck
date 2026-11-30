# AI Task Runner

커밋 메시지 생성은 켜져 있는 Agent 터미널에 입력하지 않는다. Source Control이 Tauri command `ai_generate_commit_message`를 한 번 호출하고, Rust가 일회성 프로세스를 끝낸 뒤 결과만 돌려준다. 터미널 탭은 만들지 않는다.

```text
Source Control
  → Git snapshot (staged 또는 사용자가 고른 전체)
  → 공통 프롬프트
  → 임시 디렉터리에서 Codex / Claude Code / Cursor CLI
  → 응답 정규화
  → snapshot fingerprint 재확인
  → textarea
```

설정은 기존 preferences JSON의 `commitAi`와 `projectCommitAi`다. 드롭다운은 현재 저장소의 `provider`만 바꾼다. 전역 기본값, 모델, 언어, 형식, Fallback, 허용 목록은 설정의 커밋 메시지 섹션에서 저장한다.

같은 저장소에서는 커밋 메시지 작업을 하나만 둔다. 앱 전체 동시 실행은 2개다. 취소, 저장소 제거, 앱 종료는 프로세스 그룹에 `SIGKILL`을 보낸다. 작업이 끝나면 임시 디렉터리를 지운다.

이번 범위의 task 종류는 `commit-message`뿐이다. 분기 이름, PR, 리뷰용 작업은 만들지 않았다. Agent Handoff는 이 경로를 호출하지 않는다.

진행 중 상태는 명령이 반환될 때까지 프런트가 “생성 중”으로 표시한다. 별도의 `ai:task-*` 이벤트는 두지 않았다. Fallback으로 바뀐 사실은 완료 응답의 `fallback`과 생성에 성공한 provider로 확인한다.
