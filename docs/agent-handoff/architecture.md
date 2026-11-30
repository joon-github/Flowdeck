# Agent Handoff 구조

인계는 새 서버나 LLM API 키 없이, 설치된 Agent CLI의 로컬 세션과 현재 Git 상태를 읽어 앱 데이터에 패키지를 만들고, 기존 터미널 실행으로 대상 CLI를 띄운다.

```text
터미널 탭
  → context_preview_handoff / context_commit_handoff
    → Codex | Claude | Cursor 로컬 리더
    → Git status / diff (읽기)
    → 앱 데이터 handoffs/{id}
  → 기존 terminal_create
    → 사용자 Agent 설정 인수 + 프롬프트 인수 하나
```

Rust 모듈은 `src-tauri/src/context`다.

- `sessions.rs`가 세 저장소를 읽는다. 공통 트레이트 객체는 두지 않았다. 세 형식이 작고 호출부가 하나라 분기 함수로 충분하다.
- `redact.rs`가 미리보기와 패키지 본문의 몇 가지 토큰 패턴을 가린다.
- `package.rs`가 앱 데이터에만 파일을 쓴다.
- `git::handoff_patches`가 HEAD와 porcelain을 diff 전후로 비교한다. 바뀌면 패키지를 만들지 않는다.

프론트는 `src/features/context-handoff`다. 터미널 탭의 버튼과 우클릭 메뉴만 추가한다. Activity Bar, 프로젝트 탭, Source Control은 바꾸지 않는다. 전체 대화는 Zustand에 넣지 않고, 인계된 탭의 확인 본문만 그 패널의 state에 둔다.

IPC는 네 개다.

- `context_list_sessions`
- `context_preview_handoff`
- `context_commit_handoff`
- `context_delete_handoff`

미리보기와 패키지 쓰기는 한 번의 명령으로 끝낸다. 진행 이벤트는 보내지 않는다. 세션 파일 탐색은 `spawn_blocking`에서 한다.

대상이 이미 켜져 있는 터미널로 넣는 기능과 사용량 자동 감지는 만들지 않았다. 새 터미널을 띄우는 경로만 있다.
