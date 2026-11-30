# Native Fork

Codex와 Claude Code만 Native Fork로 실행한다. 인수는 `src-tauri/src/session/mod.rs`의 `native_args`에 있다.

Codex는 세션 ID와 `-C`만 넘긴다. 도움말의 프롬프트 자리는 비운다. 그래서 Fork 직후 마지막 요청을 다시 실행하는 인수는 없다. TUI가 내부적으로 모델을 호출하는지는 실제 세션으로 보지 못했다.

Claude Code는 `--resume`과 `--fork-session`을 함께 쓴다. 없는 ID는 2.3초 만에 거절했다. 새 worktree에서는 이 명령을 쓰지 않는다. 작업 디렉터리 변경이 확인되지 않았기 때문이다. 그 조합은 컨텍스트 분기로 내려가고, 화면에 그 이유를 적는다.

Cursor CLI는 이 함수에서 오류를 반환한다. `agent fork`를 실행하지 않는다.

원본 터미널에는 `/fork`를 입력하지 않는다. 새 PTY만 사용한다.
