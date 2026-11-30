# 커밋 메시지 생성

기본 범위는 staged diff다. staged가 없으면 생성 버튼은 비활성화된다. 드롭다운의 “전체 변경으로 생성”만 unstaged와 untracked를 포함한다. 그 경우에도 `git add`는 하지 않고, `git ls-files --others --exclude-standard -z`로 읽은 내용만 diff에 붙인다. 경로에 `..`가 있으면 그 파일은 넣지 않는다.

수집 항목은 HEAD, 브랜치, 파일 목록, diff stat, 제한된 diff, 최근 제목 5개다. 초기 커밋이 없으면 로그는 비운다.

한도는 `src-tauri/src/git/commit_message.rs`의 상수다.

- 파일당 diff 8KiB
- 전체 diff 48KiB
- 최근 제목 5개, 각 200자
- 응답 4KiB
- 프런트 제한 시간 60초. 백엔드는 10초에서 120초를 받는다.

lockfile(`package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `Cargo.lock`)과 생성된 파일(`dist`, `.min.js`, `.min.css`)은 변경 사실만 남긴다. 잘린 diff에는 생략 문장을 프롬프트에 넣는다.

Fingerprint는 프로세스 안의 `DefaultHasher`로 head, branch, 범위, 파일, 제한된 diff를 해시한다. 응답을 반영하기 전에 snapshot을 다시 떠서 해시가 다르면 `stale`을 반환하고 메시지는 비운다.

사용자가 이미 적어 둔 메시지는 확인 없이 바꾸지 않는다. 생성 요청 이후 입력이 바뀌면 늦게 도착한 응답을 넣지 않는다. 생성 결과가 나와도 Commit은 누르지 않는다.

프롬프트는 `src-tauri/src/ai/prompt.rs`의 공통 문장이다. 사용자 지시가 파일 수정 금지와 충돌하면 금지 규칙을 따른다고 적는다. diff와 사용자 문장은 데이터로만 넣는다.

Auto는 허용 목록, 설치 여부, 사용량 cooldown을 지나 우선순위대로 고른다. 기본 순서는 Cursor CLI, Claude Code, Codex다. 자동 Fallback은 기본 꺼짐이다. 켜져 있을 때만 미설치, 사용량 제한, 로그인 실패에서 다음 Agent로 간다. 취소, timeout, 모델 오류, 보안 또는 권한 오류, 알 수 없는 오류는 다음 Agent를 호출하지 않는다. 사용량 제한이 확인되면 그 Agent를 15분 동안 Auto 후보에서 뺀다. 설정 화면의 “사용량 제한 초기화”가 메모리의 cooldown을 지운다. 남은 사용량은 추정하지 않는다.
