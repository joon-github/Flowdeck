# 테스트

자동으로 확인한 것:

- Codex JSONL에서 다른 작업 폴더를 제외하고, 세션이 둘이면 ID 없이 고르기를 거절한다. `developer` 메시지는 빼고 `sk-` 형태를 가린다.
- Claude JSONL에서 Bash `input.command`만 명령으로 두고 `thinking`은 제외한다. `token=` 뒤를 가린다.
- Cursor `meta.json`과 바이너리가 섞인 `store.db`에서 사용자 문장을 읽고, 다른 `cwd`와 Agent 홈 밖의 파일을 거절한다.
- 패키지는 저장소 밖에 생긴다. 미리보기를 수정하면 `conversation.jsonl`과 `commands.json`을 쓰지 않는다. UUID가 아닌 삭제는 실패한다.
- 확인 플래그가 없으면 세션을 읽기 전에 거절한다.
- 임시 저장소에서 staged가 아닌 수정과 untracked 파일을 diff만 읽고, 작업 트리 바이트는 그대로다.
- UI는 확인 버튼을 누르기 전에 commit을 호출하지 않는다. 확인 뒤에 기존 Claude 인수 뒤에 프롬프트를 붙여 새 터미널을 만들고, Codex 탭은 남긴다.

자동으로 확인하지 않은 것:

- 실제 Codex, Claude Code, Cursor 프로세스에 프롬프트를 넣어 남은 구현을 잇게 하는 여섯 방향.
- 사용량이 소진된 계정의 조회.
- 같은 저장소에서 세 Agent를 동시에 실행한 뒤 어느 터미널의 파일인지 맞추기. 현재 구현은 그 일치를 `verified`로 표시하지 않는다.
- 대용량 세션의 메모리 증가량. 파일 한도와 최근 24개 제한만 코드에 있다.
- 데스크톱 창에서 팝오버를 직접 눌러 보는 검증. 브라우저 도구가 없어 Vitest와 Rust 테스트로 대신했다.
