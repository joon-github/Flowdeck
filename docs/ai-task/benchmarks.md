# 측정

측정일은 2026-11-30이다. 사용자 저장소의 diff는 보내지 않았다. 임시 디렉터리와 짧은 문장만 사용했다. 메모리 사용량은 측정하지 않았다.

## Codex 0.171.0-alpha.13.2

`codex exec --ephemeral --sandbox read-only --color never --skip-git-repo-check --ignore-user-config -C <temp> -o <temp>/last.txt -`

stdin은 짧은 확인 문장이었다. 4.4초 뒤 exit 1. stderr에 모델 `gpt-6.2-sol`, sandbox read-only, `You've hit your usage limit`과 재시도 시각 `1:23 PM`이 있었다. last message 파일은 비어 있었다. 성공한 메시지 생성 시간은 없다.

## Cursor CLI 2026.11.22-e9042b2

`agent -p --mode ask --output-format text --trust`, stdin은 닫힘, 프롬프트는 `Reply with exactly: test ok`.

21.2초 뒤 exit 0. stdout은 `test ok`, stderr는 비어 있었다. 이 값 때문에 프런트 기본 제한 시간을 60초로 뒀다. 커밋 메시지 길이의 생성 시간은 측정하지 않았다.

같은 임시 디렉터리에서 `--trust`를 빼면 즉시 exit 1이고 “Workspace Trust Required”가 나온다.

## Claude Code 2.1.116

프롬프트를 `--tools ""`보다 앞에 두면 2.2초 만에 exit 1이었다. stderr는 `Input must be provided either through stdin or as a prompt argument when using --print`였다. `--tools`가 뒤의 인수를 소비했기 때문이다.

프롬프트를 `--tools ""` 앞에 두고 `--output-format json --permission-mode plan`으로 실행하면 80초 동안 stdout과 stderr가 비어 timeout이었다. 같은 순서의 `--output-format text`도 25초 동안 출력이 없어 timeout이었다. 성공한 Claude 메시지와 JSON 필드 실측은 없다.

## 앱 성능

UI를 막는 상시 AI 프로세스는 시작하지 않는다. 생성 명령이 실행 중일 때만 CLI가 떠 있고, 끝나면 프로세스 그룹을 종료하고 임시 디렉터리를 삭제한다. 이 경로의 상주 메모리 절감량은 측정하지 않았다.
