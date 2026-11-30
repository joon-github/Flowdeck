# 설치된 CLI 기술 검증

2026년 11월 30일 macOS에서 확인했다. 모든 모델 요청은 임시 Git 저장소에서 파일을 변경하지 않는 짧은 응답으로 실행했다. 계정 식별자와 인증 응답 원문은 남기지 않았다.

- **Claude Code 2.1.326**. 사용자 로그인 환경에서 Claude 구독 로그인과 `stream-json`의 초기화, 응답, 사용량 이벤트 및 성공 결과를 관측했다. 소진 상태의 `credits_required`는 공식 계약과 Fixture를 기준으로 구현했다. 일반 PTY에 이 이벤트가 전달된다는 전제는 두지 않는다. [Claude Agent SDK 이벤트](https://code.claude.com/docs/en/agent-sdk/typescript#sdkratelimitevent)
- **Codex CLI 0.172.0**. stdio App Server의 초기화, ChatGPT 계정 조회, `account/rateLimits/read`를 확인했다. 응답에 계정 범위 ID와 명시적인 사용 가능 여부가 있었다. 같은 실행 파일로 `codex exec --json`의 스레드 생성 및 정상 완료 이벤트를 관측했다. 샌드박스 실행 시 사용자 Codex SQLite DB를 열 수 없어, 해당 검증은 기존 로그인에 접근 가능한 환경에서 재실행했다. [Codex App Server](https://developers.openai.com/codex/app-server/) · [계정 사용량 프로토콜](https://github.com/openai/codex/blob/main/codex-rs/app-server-protocol/src/protocol/v2/account.rs)
- **Cursor CLI 2026.11.22-e9042b2**. `agent`와 `cursor-agent`가 같은 버전으로 설치되어 있었다. 구독 로그인과 ACP 초기화의 프로토콜 버전 및 기능 응답을 확인했다. 새 Worktree에서는 stdin과 인수 방식 모두에서 작업 공간 신뢰 확인에 막혀, 인증된 성공 응답과 실제 구독 한도 응답은 관측하지 못했다. [Cursor ACP](https://cursor.com/docs/cli/acp) · [Cursor CLI 출력 형식](https://cursor.com/docs/cli/reference/output-format)


관리형 프롬프트 입력을 탭으로 이동한 뒤 임시 저장소에서 짧은 요청을 두 번 보냈다. Claude와 Codex는 첫 실행에서 받은 세션 ID로 재개해 첫 요청의 내용을 정확히 답했다. Cursor는 첫 실행에서 Worktree 신뢰 확인을 요구했으며, 해당 환경에서 후속 요청의 실제 재개는 확인하지 못했다.


승인 UI 검증에서는 임시 저장소에서 Claude와 Codex의 승인 요청에 거절과 일회 허용을 각각 반환했다. Claude의 출력 명령과 Codex의 로컬 Git 설정 기록에서 승인 결과를 확인했다. Codex App Server는 외부에서 작업 폴더를 지정하는 RPC 인수를 사용하지 않아도 프로세스의 Worktree를 반환했다. Cursor ACP는 초기화 및 요청 완료를 확인했고, 실제 승인 요청은 이번 테스트에서 발생하지 않았다.
