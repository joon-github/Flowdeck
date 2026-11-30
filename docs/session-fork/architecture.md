# Session Fork

Fork는 원본 터미널을 바꾸지 않고 새 터미널을 연다. Handoff는 하던 일을 다른 Agent가 이어 받는 기능이고, Fork는 원본을 남긴 채 다른 대화를 시작하는 기능이다.

같은 Agent이고 공식 명령이 확인된 경우에만 Native Fork다.

- Codex: `codex fork -C <작업 디렉터리> <세션 ID>`. 프롬프트는 붙이지 않는다.
- Claude Code: 같은 작업 디렉터리에서만 `claude --resume <세션 ID> --fork-session -n <이름>`.
- Cursor CLI: Native Fork 명령이 없다.

그 외에는 기존 Context Package를 만들고, Handoff 프롬프트 대신 대기 문장을 첫 인수로 전달한다. 그 문장은 미완료 작업을 실행하지 말고 사용자 입력을 기다리라고 한다. PTY에서는 첫 사용자 입력까지 모델 호출을 미루는 방법이 없어, 컨텍스트 분기는 이 안내 때문에 모델이 한 번 응답할 수 있다.

새 세션 ID는 공식 명령이 돌려주지 않는다. 가장 최근 세션 파일을 결과로 단정하지 않는다. 기록의 `targetSessionId`는 비어 있고, 같은 ID를 결과로 적으면 거절한다.

대화형 터미널에 저장된 인수는 복사하지 않는다. 실행 파일 경로만 기존 Agent 설정을 쓴다.

작업 디렉터리가 저장소 루트이거나 그 저장소의 worktree일 때만 터미널 cwd로 허용한다.
