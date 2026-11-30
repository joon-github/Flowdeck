# Flowdeck

여러 Git 저장소를 한 창에서 관리하고, 프로젝트마다 셸과 AI Agent CLI(Claude Code, Codex, Cursor CLI)를 실행하는 데스크톱 앱입니다. Tauri 2, React 19와 시스템 Git을 사용합니다. 앱에는 별도 서버나 자체 AI 인증이 없고, 설치된 CLI의 로그인과 설정을 그대로 사용합니다.

## 주요 기능

### Git 작업 공간

- 여러 저장소를 프로젝트 탭으로 등록하고 재실행 시 복원합니다. 파일 시스템 감시로 비활성 탭의 변경사항도 자동 반영합니다.
- Stage/Unstage, Commit, Fetch/Pull/Push, 브랜치 전환을 제공합니다.
- 나란히 보기/인라인 Diff와 hunk 및 줄 단위 부분 스테이징을 지원합니다.
- 커밋 그래프가 포함된 이력과 커밋별 변경 파일을 조회합니다.
- Stash 적용·삭제, Worktree 생성·정리, base/ours/theirs를 비교하는 병합 충돌 편집기를 제공합니다.

### 터미널과 Agent CLI

- 저장소별 PTY 터미널(xterm.js)을 탭과 분할로 사용합니다. 프로젝트를 전환해도 프로세스는 유지됩니다.
- 설치된 Agent CLI를 탐색해 실행하고, 실행 인수는 전역 또는 프로젝트별로 설정합니다.
- **Agent Handoff** — 현재 Agent 세션과 Git 상태로 컨텍스트 패키지를 만들어 다른 Agent가 작업을 이어 받습니다. ([문서](docs/agent-handoff/architecture.md))
- **Session Fork** — 원본 대화는 유지한 채 새 터미널에서 분기된 대화를 시작합니다. Codex와 Claude Code는 공식 fork 명령을 사용합니다. ([문서](docs/session-fork/architecture.md))

### Auto Agent

- 하나의 Worktree와 하나의 터미널 탭에서 Task를 유지하며, CLI 구조화 모드로 요청을 전달합니다. 출력은 Markdown으로 렌더링합니다.
- 실행 중 CLI의 승인 요청(명령, 변경 범위)을 탭 안에서 허용하거나 거절합니다.
- 사용량 한도가 확인되면 다른 Agent로 전환해 작업을 이어갑니다. 수동 전환과 대화형 터미널에서 이어가기도 지원합니다. ([문서](docs/agent-failover/architecture.md), [제약](docs/agent-failover/limitations.md))

### AI 커밋 메시지

- staged 변경(또는 선택 시 전체 변경)으로 커밋 메시지를 생성합니다. 일회성 CLI 프로세스를 임시 디렉터리에서 실행하며, 커밋은 자동으로 하지 않습니다.
- 모델, 언어, 형식, Fallback 순서를 전역 또는 프로젝트별로 설정합니다. ([문서](docs/ai-task/commit-message.md))

## 개발 환경

- Git 2.30 이상, Node.js 24 LTS, pnpm 11, Rust stable 1.92 이상
- macOS에서는 Xcode Command Line Tools를 설치합니다. 다른 플랫폼은 [Tauri 사전 요구사항](https://v2.tauri.app/start/prerequisites/)을 참고하세요.
- Agent 기능을 쓰려면 `claude`, `codex`, `cursor-agent` 중 사용할 CLI를 설치하고 로그인해 둡니다.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

## 사용 시 유의사항

상단의 추가 버튼으로 신뢰할 수 있는 저장소를 등록합니다. 등록한 프로젝트의 Git hook, credential helper와 직접 시작한 에이전트는 시스템 사용자 권한으로 실행됩니다. CLI 인증과 데이터 전송은 사용하는 CLI의 설정을 따르며, 앱은 비밀번호나 API 키를 수집하지 않습니다. Git에서 대화형 인증이나 서명 입력을 요구하면 프로젝트 터미널에서 명령을 실행할 수 있습니다.

Worktree 삭제와 브랜치 삭제 같은 파괴적 작업은 실행 전에 확인을 받습니다.

## 프로젝트 구조

| 경로 | 내용 |
| --- | --- |
| `src/features` | 기능별 UI (source-control, diff, history, terminal, agent-failover, context-handoff, session-fork, settings 등) |
| `src/services/tauri` | Tauri IPC 계약 |
| `src-tauri/src` | Rust 네이티브 기능 (git, terminal, orchestration, context, ai) |
| `docs` | 설계·제약·검증 문서 |

## 검증

```sh
pnpm typecheck
pnpm test
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm tauri build --bundles app -- --locked
```

테스트는 실제 사용자 프로젝트 대신 임시 저장소와 로컬 bare remote를 사용합니다. macOS 릴리스 빌드 명령은 로컬 실행용 ad-hoc 서명을 적용합니다. [Tauri macOS 코드 서명](https://v2.tauri.app/distribute/sign/macos/#ad-hoc-signing)

## 문서

[아키텍처](docs/architecture.md) · [개발 로드맵](docs/roadmap.md) · [macOS 검증 및 성능](docs/performance.md)

