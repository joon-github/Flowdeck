# 세션 Adapter

세 리더는 `AgentProvider`로 갈라지고, 결과는 `SessionRecord`로 모은다. 역할은 `user`, `assistant`, 명령 문자열, 도구 문자열이다. 원본에 완료 목록이나 차단 사유가 별도 필드로 있는 경우에만 채우려고 했으나, 확인한 Codex JSONL과 Claude JSONL, Cursor blob에는 그 필드를 신뢰할 구조가 없어 비워 둔다.

## Codex

홈은 `CODEX_HOME` 또는 `~/.codex`. `sessions/**/*.jsonl`만 본다. 파일은 최대 3000개, 목록은 최근 200개다.

첫 줄이 `session_meta`이고 `payload.cwd`가 등록된 저장소 루트와 같을 때만 후보가 된다. 본문은 `response_item`이면서 `payload.type == message`인 줄이다. `developer`는 넣지 않는다. reasoning, `event_msg`, `turn_context`는 대화로 쓰지 않는다.

이 버전의 샘플에는 shell 명령 item이 없었다. 명령 절은 비어 있을 수 있다.

`.jsonl.zst`는 읽지 않는다. 2026-11-30 기준으로 그 확장자는 465개였고, 가장 최근 시각은 2026-11-18이었다. 같은 날의 최신 세션은 `.jsonl`이었다.

## Claude Code

홈은 `CLAUDE_CONFIG_DIR` 또는 `~/.claude`. `projects/*/*.jsonl`의 첫 줄 `cwd`로 거른다. 경로를 인코딩한 디렉터리 이름만으로 맞추지 않는다. 한 단계만 보므로 `subagents/`는 목록에 없다. 2026-11-30에 projects 아래 JSONL은 468개였고 그중 410개가 subagents였다.

`isSidechain` 줄, `thinking` 블록은 건너뛴다. Bash 도구는 `input.command` 문자열만 명령으로 둔다. 다른 도구는 이름만 도구 목록에 둔다. 도구 결과는 사용자가 도구 로그를 켠 경우에만 미리보기에 들어간다.

## Cursor

홈은 `CURSOR_HOME` 또는 `~/.cursor`. `chats/*/*/meta.json`의 `cwd`로 거른다. 본문은 `store.db`와 `store.db-wal`을 읽어 수정하지 않는다. SQLite를 열지 않는다. `{"role"`로 시작하는 JSON 객체만 고른다. 문자열 안의 제어 문자는 공백으로 바꿔 파싱하고, 8MB를 넘는 파일과 200KB를 넘는 객체는 건너뛴다. `system`과 `<user_info>...</user_info>` 앞머리는 사용자 목표에서 뺀다.

한 `store.db`(7,491,584바이트)에서 `{"role"`는 286번 나왔다. 엄격한 JSON 파서는 그중 109개만 복원했다. 사용자 4, assistant 36, tool 69였다. 나머지는 UTF-8이 깨졌거나 문자열 안에 제어 문자가 있었다. 앱 리더는 제어 문자에는 더 관대하지만, 바이너리로 끊긴 객체는 여전히 빠진다. 그래서 Cursor 미리보기에는 제한된 기록이라는 경고가 따른다.

`agent acp`로는 세션을 조회하지 않는다. help에 목록 조회 옵션이 없고, 일반 PTY 세션과 ACP 세션이 같은 저장소인지는 확인하지 않았다.
