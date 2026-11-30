# Agent Handoff 실현 가능성

측정일: 2026-11-30. 세 CLI에 프롬프트를 넣거나 모델을 호출하지 않았다. `--version`과 `--help`, 로컬 파일의 형식만 확인했다.

| 검증 항목 | Codex | Claude Code | Cursor |
|---|---|---|---|
| CLI 버전 | codex-cli 0.171.0-alpha.13.2. 실행 파일은 `/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex` | 2.1.116. `/opt/homebrew/bin/claude` | 2026.11.22-e9042b2. `~/.local/bin/agent`와 `cursor-agent` |
| 세션 조회 | `~/.codex/sessions`의 rollout JSONL 첫 줄 `session_meta.payload.cwd`, `session_id`. `CODEX_HOME`을 따른다. App Server는 띄우지 않았다 | `~/.claude/projects/<인코딩된 경로>/*.jsonl`의 `cwd`, `sessionId`. 디렉터리 이름이 아니라 `cwd`로 거른다. `CLAUDE_CONFIG_DIR`을 따른다 | `~/.cursor/chats/<hash>/<id>/meta.json`의 `cwd`. `CURSOR_HOME`을 따른다. `agent ls`는 대화형 resume이고 기계가 읽을 목록이 아니다 |
| 대화 기록 추출 | JSONL의 `response_item` / `message`. `developer`와 reasoning은 제외. 샘플에서 명령 결과는 별도 item으로 나오지 않았다 | `user`/`assistant`의 text. `thinking`은 제외. Bash 도구의 `input.command`만 명령으로 보관 | `store.db`와 `store.db-wal` 안의 `{"role":...}` JSON. `system`은 제외 |
| Session ID 매핑 | 파일의 `session_id`와 작업 폴더가 일치하면 `inferred`. PTY와 UUID를 연결하는 기록은 없다 | 파일의 `sessionId`와 `cwd`가 일치하면 `inferred` | 디렉터리 이름과 `meta.json`의 `cwd`가 일치하면 `inferred` |
| 사용량 없는 조회 | 로컬 파일 읽기만 하므로 모델 호출은 없다. 사용량이 소진된 상태에서는 시험하지 않았다 | 같음. 미검증 | 같음. 미검증 |
| 초기 프롬프트 전달 | `codex [PROMPT]`. `codex exec`는 비대화형이라 터미널 인계에 쓰지 않는다 | `claude [prompt]`. `-p/--print`는 쓰지 않는다 | `agent [prompt...]` |
| 지원 제약 | `.jsonl.zst` 465개는 읽지 않는다. 측정 시점의 최신 세션 파일은 2026-11-30의 `.jsonl` 104개 중 하나였다. 첫 레코드 키에 `session_id`, `cwd`가 있었다 | 프로젝트 바로 아래 JSONL만 본다. `subagents` 410개는 목록에 넣지 않는다. `isSidechain` 줄은 읽기에서 건너뛴다 | ACP `session/list`는 `agent acp --help`에 없었다. `~/.cursor/acp-sessions`는 없었다. store.db는 완전한 JSON 스트림이 아니다 |

## Cursor CLI와 ACP

`agent acp`는 ACP 서버를 시작한다. help에는 `session/list`나 `session/load` 옵션이 없다. 일반 PTY 세션을 ACP로 다시 열 수 있는지는 호출해 보지 않았다. ACP를 상시 실행하지 않고, 이미 저장된 `~/.cursor/chats`만 읽는다.

이 머신에서는 Cursor IDE 대화로 보이는 채팅 ID의 `meta.json` `cwd`가 현재 저장소와 같았다. IDE 기록과 CLI 기록이 항상 같은 저장소라고 단정하지 않는다. 같은 폴더에 세션이 여러 개면 사용자가 고르기 전에는 인계하지 않는다.

## 사용량 소진

세 제품 모두 사용량이 실제로 소진된 상태를 재현하지 못했다. 조회 경로는 로컬 읽기라 모델을 부르지 않는다. 소진 상태에서 파일이 계속 갱신되는지는 미검증이다.

## 여섯 방향

Codex, Claude Code, Cursor는 모두 원본이 될 수 있고 대상이 될 수 있다. 대상 실행은 기존 터미널 생성에 프롬프트 인수 하나를 덧붙이는 같은 경로다. 대상 Agent가 요구사항을 이해하고 남은 구현을 이어서 끝냈는지는 모델 호출이 필요하므로 검증하지 않았다.
