# Worktree

기본은 현재 작업 디렉터리다. 브랜치와 worktree를 만들지 않는다. 화면은 같은 디렉터리에서 동시에 고치면 충돌할 수 있다고 알려 준다.

새 worktree는 기존 `worktree_create`만 사용한다. 폴더는 저장소 부모 아래의 한 단계 이름이고, 브랜치는 새 이름이다. 경로는 기존 검사 그대로다.

미커밋 포함을 켠 경우에만 원본을 읽어서 새 worktree에 복사한다.

- 충돌이 있으면 복사하지 않는다.
- staged diff는 `git apply --index`
- unstaged diff는 `git apply`
- untracked는 ignore 밖의 일반 파일만 복사한다.
- `.env`, `credentials.json`, `id_rsa` 이름은 건너뛴다.
- 심볼릭 링크와 2MiB를 넘는 untracked 파일은 건너뛴다.
- 원본에서 commit, stash, reset, add를 하지 않는다.

복사가 실패해도 만들어진 worktree는 지우지 않는다. 원본 삭제는 하지 않는다.

임시 저장소 테스트에서 staged `staged`, worktree `worktree`, untracked `fresh`가 새 worktree에 분리되어 들어갔고 원본 porcelain은 그대로였다. ignore된 파일은 복사되지 않았다. 실제 Agent가 그 worktree에서 작업하는 경로는 실행하지 않았다.
