# 보안

커밋 메시지 생성은 소스 diff를 사용자가 고른 Agent의 외부 서비스로 보낼 수 있다. 처음 생성할 때 이 사실을 묻고, 동의하면 전역 `commitAi.accepted`만 저장한다. 프로젝트 override에서 AI를 끄거나 허용 Agent를 줄일 수 있다. Fallback도 그 허용 목록 안에서만 움직인다.

실행은 저장소 밖 임시 디렉터리에서 한다. 인수와 프로그램 경로는 배열로 넘기고, 셸 문자열로 합치지 않는다. Codex는 stdin, Claude와 Cursor는 확인된 인터페이스라 프롬프트를 인수 하나로 넘긴다.

Codex는 `--sandbox read-only`와 `--ephemeral`을 켠다. Claude는 `--permission-mode plan`, `--tools ""`, `--no-session-persistence`를 켠다. Cursor는 `--mode ask`와 임시 디렉터리에 대한 `--trust`만 켠다. 승인 우회 플래그는 쓰지 않는다.

임시 디렉터리만으로 도구 사용이 불가능해진다고 보지 않는다. Cursor ask mode도 모든 파일 접근을 막았다고 확인하지 못했다. Claude print mode는 80초 동안 출력이 없어, 그 플래그 조합이 도구를 실제로 막는지 이 머신에서 확인하지 못했다.

로그와 오류 문구는 원문 stderr를 그대로 보여 주지 않는다. 분류용으로 stderr를 읽은 뒤 짧은 한글 문구만 반환하고, 그 문구는 기존 redact를 한 번 더 거친다.

사용자 지시사항은 2,000자로 자르고, 프롬프트의 수정 금지와 명령 실행 금지를 해제하지 못한다. 모델 이름에 공백, 줄바꿈, NUL, 선행 `-`가 있으면 거부한다. 실행 파일은 절대 경로이거나 경로 구분자가 없는 이름만 허용한다.

AI 작업은 `git add`, `git commit`, `git push`를 호출하지 않는다. 전체 범위 분석도 인덱스에 쓰지 않는다.
