# Provider 실행

2026-11-30에 이 머신에 설치된 CLI를 기준으로 인수를 정했다. 도움말에 없는 플래그는 넣지 않았다.

| Agent | 버전 | 실행 파일 |
|---|---|---|
| Codex CLI | 0.171.0-alpha.13.2 | `codex` |
| Claude Code | 2.1.116 | `claude` |
| Cursor CLI | 2026.11.22-e9042b2 | `agent`, 없으면 `cursor-agent` |

설정에 실행 파일 경로가 있으면 그 경로만 쓴다. 대화형 터미널의 인수는 복사하지 않는다. 그 인수에는 sandbox를 끄는 값이 들어갈 수 있다.

공통 작업 디렉터리는 저장소가 아닌 `gitworkspace-ai-{uuid}` 임시 디렉터리다. 권한은 `0700`이다. 환경은 프로세스 환경을 물려받아 기존 로그인을 쓰고, `PATH`는 앱의 path env로 덮는다. `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR`는 제거한다.

## Codex

```text
codex exec --ephemeral --sandbox read-only --color never
  --skip-git-repo-check --ignore-user-config
  -C <temp> -o <temp>/last.txt [-m <model>] -
```

프롬프트는 stdin이다. 메시지는 stdout이 아니라 `-o` 파일을 읽는다. `--json`은 쓰지 않았다. `--dangerously-bypass-approvals-and-sandbox`와 `--trust`는 쓰지 않는다. `--ignore-user-config`를 켜도 도움말은 인증이 `CODEX_HOME`을 쓴다고 한다.

## Claude Code

```text
claude -p --no-session-persistence --output-format json
  --permission-mode plan [--model <model>]
  <prompt> --tools ""
```

`--tools`는 가변 인수라 프롬프트보다 앞에 두면 프롬프트를 삼킨다. 그래서 프롬프트를 `--tools ""` 앞에 둔다. `--bare`와 `--dangerously-skip-permissions`는 쓰지 않는다. 파서는 JSON의 `result` 문자열을 읽고 `is_error`가 참이면 실패로 본다. 이 필드 구성은 픽스처로만 확인했다. 아래 실측에서는 stdout이 비어 있었다.

## Cursor CLI

```text
agent -p --mode ask --output-format text --trust [--model <model>] <prompt>
```

빈 임시 디렉터리에서 `--trust` 없이 실행하면 즉시 종료하며 “Workspace Trust Required”가 나온다. `--trust`는 그 임시 경로에만 붙인다. 사용자 저장소에는 붙이지 않는다. `--force`와 `--yolo`는 쓰지 않는다. `--mode ask`가 파일 접근과 도구를 모두 막는다고 보지 않는다. 메시지는 stdout 텍스트다.

모델은 커밋 메시지 설정의 문자열만 넘긴다. 비어 있으면 CLI 기본 모델이다. 모델 목록을 조회해 고정 목록으로 넣지 않는다.
