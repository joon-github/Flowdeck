# Native Fork 확인

확인일 2026-11-30. 사용자 저장소의 실제 대화는 분기하지 않았다. Codex는 사용량 제한 상태였고, 성공한 Fork는 사용자 세션 파일을 새로 만든다.

| Agent | 확인한 버전 | 명령 | 결과 |
|---|---|---|---|
| Codex | 0.171.0-alpha.13.2 | `codex fork [SESSION_ID]` | 도움말에 있다. `-C`로 작업 루트를 지정한다. `--worktree`도 있으나 GitWorkspace worktree와 겹치므로 쓰지 않는다. |
| Claude Code | 2.1.116 | `claude --resume <SESSION_ID> --fork-session` | 도움말에 있다. `-n`으로 표시 이름을 준다. 작업 디렉터리를 바꾸는 전용 옵션은 이 도움말에서 확인하지 못했다. |
| Cursor CLI | 2026.11.22-e9042b2 | 없음 | `agent --help`에 fork 하위 명령이 없다. `agent fork`는 프롬프트로 해석되어 임시 디렉터리에서 Workspace Trust Required가 나왔다. `--resume`는 같은 세션을 다시 연다. |

없는 세션:

- Codex `fork 00000000-0000-0000-0000-000000000000`를 `TERM=xterm-256color` PTY에서 실행하면 약 1초 뒤 `No saved session found with ID`로 끝났다. TTY가 없고 `TERM=dumb`이면 그 전에 확인 프롬프트를 거절한다.
- Claude `--resume 00000000-0000-0000-0000-000000000000 --fork-session`은 2.3초 뒤 exit 1, `No conversation found with session ID`.
- 둘 다 새 세션 파일을 만들지 않았다. 원본 세션을 수정하는 경로는 실행되지 않았다.

확인하지 못한 것:

- 실제 대화를 Fork한 뒤 새 세션 ID가 생기는지
- 분기 세션이 원본에만 있는 문장을 기억하는지
- 원본 기록 파일이 바이트 단위로 그대로인지
- Fork를 여는 순간 모델 호출이 있는지
- 사용량 제한 중에 기존 세션 Fork가 열리는지
- Native Fork가 새 worktree를 작업 루트로 쓰는지

Cursor는 같은 세션을 두 프로세스가 동시에 resume하지 않는다. 같은 Agent 분기도 컨텍스트 분기다. 화면에는 Native Fork라고 적지 않는다.
