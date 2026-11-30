# 보안

세션 파일은 기존 리더로 읽기만 한다. Fork 코드는 세션 파일을 복사하거나 고치지 않는다.

실행 파일과 인수는 배열로 넘긴다. `--dangerously-bypass-approvals-and-sandbox`, `--trust`, `--yolo`, `-f`는 쓰지 않는다.

컨텍스트 분기와 다른 Agent 분기는 `confirmed` 없이는 계획할 수 없다. 패키지는 기존 redact를 거친다.

터미널 cwd는 등록된 저장소 루트이거나 `git worktree list`에 있는 경로만 허용한다.

미커밋 복사에서 부모 경로와 절대 경로는 건너뛴다. 원본 인덱스와 작업 트리를 갱신하는 Git 명령은 복사 함수에 없다.
