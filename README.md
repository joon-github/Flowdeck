# Flowdeck

여러 Git 저장소를 한 창에서 관리하고, 각 프로젝트 안에서 Git 작업, 파일 편집, 터미널, AI Agent CLI를 함께 다루는 macOS 데스크톱 앱입니다. Tauri 2, React 19, Rust와 시스템 Git을 사용합니다.

## 컨셉

개발 중에는 Git 클라이언트, 편집기, 터미널, AI Agent 사이를 계속 오가게 됩니다. Flowdeck은 이 흐름을 프로젝트 하나 안에 모아 맥락이 끊기지 않게 하는 것을 목표로 합니다.

- **저장소 중심**: 프로젝트마다 변경 내용, 이력, 브랜치, 터미널, Agent 작업이 연결됩니다.
- **로컬 우선**: Git과 Agent CLI는 이 Mac에서 실행하며, 설치된 CLI의 로그인과 설정을 그대로 사용합니다.
- **사람이 최종 결정**: AI가 만든 커밋 메시지, PR 초안, 리뷰는 자동으로 적용되지 않습니다. 브랜치와 Worktree 삭제 같은 파괴적 작업은 확인을 받습니다.

## 주요 기능

### 저장소와 작업 공간

- 여러 저장소를 프로젝트 탭으로 등록하고 재실행 시 복원합니다.
- 파일 시스템 감시로 비활성 프로젝트에서 일어난 변경도 자동 반영합니다.
- 홈과 사용량 화면에서 프로젝트와 Agent 사용 현황을 확인합니다.
- 사이드바와 터미널은 작업 공간의 원하는 쪽에 도킹할 수 있습니다.

### Git

- 상태 확인, Stage와 Unstage, 커밋, Fetch, Pull, Push, 브랜치 전환
- 나란히 보기와 인라인 Diff, hunk 및 줄 단위 부분 스테이징
- 커밋 그래프가 포함된 이력과 커밋별 변경 파일 조회
- Stash 적용과 삭제, Worktree 생성과 정리
- base, ours, theirs를 비교하는 병합 충돌 편집기

### Pull Request

- `gh` CLI로 PR 목록, 상세, diff를 조회하고 생성, 게시, 리뷰 제출, 병합을 처리합니다.
- base와 head 브랜치를 골라 커밋과 파일 diff를 비교합니다.
- AI로 PR 초안과 리뷰를 만든 뒤 리뷰 입력란에서 편집하고 제출합니다.

### AI 커밋 메시지

- staged 변경으로 커밋 메시지를 생성합니다. 전체 변경을 대상으로 고를 수도 있습니다.
- 생성은 임시 디렉터리에서 실행하는 일회성 CLI 프로세스로 처리하며, 커밋은 자동으로 하지 않습니다.
- 모델, 언어, 형식, Fallback 순서를 전역 또는 프로젝트별로 설정합니다. ([문서](docs/ai-task/commit-message.md))

### 파일 탐색과 편집

- 파일 탐색기에서 텍스트와 이미지를 미리 봅니다. `.git`은 표시하지 않습니다.
- CodeMirror 기반 에디터로 텍스트 파일을 편집하고 저장합니다. 저장은 임시 파일을 만든 뒤 교체하는 방식이며 파일 권한을 유지합니다.
- TypeScript와 JavaScript 파일을 열면 로컬 언어 서버가 오류 표시, 자동완성, 타입 정보, 정의 이동을 제공합니다. Python, CSS, HTML, JSON, YAML, Bash 파일을 처음 열면 편집기 상단에서 해당 언어 서버를 설치할 수 있고, Rust와 Go는 `PATH`의 rust-analyzer와 gopls를 사용합니다. `F12` 또는 `⌘`(Windows·Linux는 `Ctrl`)를 누른 채 클릭하면 저장소 안의 정의를 엽니다.
- 편집 중 디스크의 내용이 바뀌었으면 저장 전에 충돌을 알려 줍니다.
- UTF-8 텍스트 파일 512 KB 이하를 대상으로 하며, BOM과 줄바꿈 형식을 보존합니다.

### 터미널

- 저장소별 PTY 터미널(xterm.js)을 탭과 분할로 사용합니다.
- 프로젝트를 전환해도 실행 중인 프로세스는 유지됩니다.
- 실행이 끝난 프로세스의 종료 상태를 표시하고, 실행 중인 터미널을 닫을 때 확인합니다.

### 모바일 연결

휴대폰 브라우저에서 등록한 프로젝트의 관리형 Agent 작업과 최근 출력을 보고, 질문에 답하거나 권한 요청을 한 번 허용할 수 있습니다. 비밀 입력이 필요한 질문은 Mac에서 답변합니다.

하단 **홈**에서 진행 중인 작업과 대기 중인 질문을 확인하고, **Agent**에서 새 작업을 시작하거나 이전 대화를 열 수 있습니다. 프롬프트를 보내면 해당 작업의 대화로 이동합니다. CLI가 중간 텍스트를 제공하면 답변이 작성되는 도중에 표시되고, 완료된 답변은 대화 기록에 저장됩니다. 같은 대화에서 질문에 답하고 권한 요청을 처리하거나, 작업이 끝난 뒤 후속 프롬프트를 보낼 수 있습니다.

1. Mac과 휴대폰을 같은 Tailscale 네트워크에 연결합니다.
2. Flowdeck 상단의 휴대폰 아이콘에서 **모바일 연결 시작**을 누릅니다. 주소와 일회용 연결 코드가 자동으로 준비됩니다.
3. 휴대폰 카메라로 QR을 스캔하고 열린 화면에서 **연결하기**를 누릅니다. iPhone에서는 Safari의 **홈 화면에 추가**로 실행 아이콘을 만들 수 있습니다.

Tailscale에서 HTTPS 사용을 처음 요청하면 **Tailscale에서 승인** 버튼으로 승인 화면을 엽니다. 서버를 중지하거나 Flowdeck을 종료하면 앱이 시작한 Serve도 종료됩니다. 기존 Serve 설정이 같은 로컬 서버를 가리키면 앱에서 재사용합니다. 자동 연결에 실패하면 **수동 연결 설정**을 사용할 수 있습니다. [Tailscale Serve 설정](https://tailscale.com/docs/features/tailscale-serve) · [아이폰 홈 화면 웹 앱](https://support.apple.com/guide/iphone/open-as-web-app-iphea86e5236/ios)

### AI Agent 협업

지원하는 CLI는 Claude Code, Codex CLI, Cursor CLI입니다. 사용할 CLI를 설치하고 로그인해 두어야 합니다.

- **코드 리뷰 요청**: Diff나 파일 편집기에서 줄 옆 버튼 또는 우클릭 메뉴로 의견을 추가합니다. 편집기 헤더에서 의견을 모아 Agent에게 보내고, 변경 결과를 확인한 뒤 해결됨으로 표시할 수 있습니다.

- **Auto Agent**: Worktree 하나와 터미널 탭 하나에서 Task를 이어 받습니다. CLI 구조화 모드로 요청을 전달하고 출력을 Markdown으로 보여줍니다. 실행 중 CLI의 승인 요청(명령, 변경 범위)은 탭에서 허용하거나 거절합니다. ([문서](docs/agent-failover/architecture.md))
- **Failover**: 사용량 한도가 확인되면 다른 Agent로 전환해 작업을 이어갑니다. 수동 전환과 대화형 터미널에서 이어가기도 지원합니다. ([제약](docs/agent-failover/limitations.md))
- **Agent Handoff**: 현재 Agent 세션과 Git 상태로 컨텍스트 패키지를 만들어 다른 Agent가 이어 받게 합니다. 모델의 내부 상태를 옮기지 않고, 로컬 `context.md` 경로와 요구사항 발췌를 전달합니다. ([문서](docs/agent-handoff/architecture.md))
- **Session Fork**: 원본 대화는 유지한 채 분기된 대화를 새 터미널에서 시작합니다. Codex와 Claude Code는 공식 fork 명령을 사용합니다. ([문서](docs/session-fork/architecture.md))

## 설치와 실행

### 개발 환경

- Git 2.30 이상, Node.js 24 LTS, pnpm 11, Rust stable 1.92 이상
- macOS에서는 Xcode Command Line Tools를 설치합니다. 다른 플랫폼은 [Tauri 사전 요구사항](https://v2.tauri.app/start/prerequisites/)을 참고하세요.
- Agent 기능을 쓰려면 `claude`, `codex`, `cursor-agent` 중 사용할 CLI를 설치하고 로그인해 둡니다.
- PR 기능을 쓰려면 `gh`를 설치하고 로그인해 둡니다.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

## 아키텍처

```text
React + Zustand            src/features, src/services/tauri
   │  목적별 Tauri command (IPC 입력은 Rust에서 검증)
Rust                       src-tauri/src
   │  git · terminal · orchestration · context · repository · watcher · ai
시스템 Git · 셸 · Agent CLI · 파일 시스템
```

| 경로 | 내용 |
| --- | --- |
| `src/features` | 기능별 UI (source-control, diff, history, pull-requests, files, terminal, agent-failover, context-handoff, session-fork, usage, settings 등) |
| `src/services/tauri` | Tauri IPC 계약 |
| `src-tauri/src` | Rust 네이티브 기능 (git, repository, terminal, orchestration, context, ai, watcher) |
| `docs` | 설계, 제약, 검증 문서 |

주요 설계 선택은 다음과 같습니다.

- Git은 시스템 Git을 인수 배열로 실행합니다. 셸 문자열을 조합하지 않고, 등록된 저장소 경로만 작업 대상으로 씁니다.
- 저장소별 잠금으로 Git 변경을 직렬화하고, 프런트엔드는 revision을 비교해 늦게 도착한 상태 응답을 버립니다.
- 터미널 프로세스의 수명은 프로젝트 탭 전환과 분리되어 있습니다.
- 앱은 비밀번호나 API 키를 수집하지 않습니다. 인증과 데이터 전송은 사용하는 CLI의 설정을 따릅니다.

## 사용 시 유의사항

등록하는 저장소는 신뢰할 수 있는 저장소만 사용하세요. 등록한 프로젝트의 Git hook, credential helper, 직접 시작한 Agent는 시스템 사용자 권한으로 실행됩니다. Git이 대화형 인증이나 서명 입력을 요구하면 프로젝트 터미널에서 명령이 실행될 수 있습니다.

## 검증

```sh
pnpm typecheck
pnpm test
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm tauri build --bundles app -- --locked
```

테스트는 실제 사용자 프로젝트 대신 임시 저장소와 로컬 bare remote를 사용합니다. macOS 릴리스 빌드는 로컬 실행용 ad-hoc 서명을 적용합니다. ([Tauri macOS 코드 서명](https://v2.tauri.app/distribute/sign/macos/#ad-hoc-signing))

### 성능 측정 (macOS, Apple Silicon 릴리스 빌드)

| 항목 | 결과 |
| --- | --- |
| 빈 작업 공간 첫 창 표시 | 0.47초 |
| 임시 저장소 10개 복원 후 첫 창 표시 | 1.11초 |
| 앱 프로세스 물리 메모리 | 35 MiB 안팎 |
| 번들 크기 | 15.58 MiB |
| 변경 파일 10,000개 저장소의 Git 상태 명령 중앙값 | 22.7ms |

대기 메모리 목표 150 MB는 WebKit 프로세스를 포함한 RSS 합계 기준으로 초과했습니다. 자세한 조건은 [성능 문서](docs/performance.md)를 참고하세요.

## 알려진 제약

- **플랫폼**: macOS에서만 검증했습니다. Windows와 Linux 검증은 로드맵의 4단계에 남아 있습니다.
- **AI 커밋 메시지**: 세 CLI 모두 실제 diff로 커밋 메시지를 끝까지 생성하는 검증은 완료하지 않았습니다. ([문서](docs/ai-task/limitations.md))
- **Failover**: Codex 한도 감지는 픽스처 테스트로 확인했습니다. Cursor 사용량 조회와 실제 소진 이벤트는 검증하지 못했습니다. 한도 리셋 이후 자동 재개는 지원하지 않습니다.
- **Session Fork**: 분기 후 실제 대화 동작은 측정하지 않았습니다. Cursor에는 fork 명령이 없습니다.
- **Agent Handoff**: Cursor 기록은 일부만 읽습니다. Codex의 압축된 세션 파일(`.jsonl.zst`)은 읽지 않습니다.
- **관리형 Auto Agent**: 사용자 지정 CLI 인수와 일반 PTY 입력은 연결되지 않습니다. 대화형 확인이 필요한 요청은 대화형 CLI에서 처리합니다.
- **편집기**: TypeScript·JavaScript 언어 서버를 앱에 포함합니다. 그 밖의 언어 서버는 `src-tauri/src/lsp/catalog.rs`에 고정한 버전을 앱 데이터 폴더의 `language-servers/`에 npm으로 설치합니다. 실행에는 Node.js 22.22.2 이상이 필요하며 연결 상태는 편집기 헤더에서 확인할 수 있습니다.
- **PR 기능**: `gh` CLI 설치와 인증이 필요합니다.

## 문서

- [아키텍처](docs/architecture.md)
- [개발 로드맵](docs/roadmap.md)
- [macOS 검증 및 성능](docs/performance.md)
- [AI 커밋 메시지](docs/ai-task/commit-message.md)
- [Agent Failover](docs/agent-failover/architecture.md)
- [Agent Handoff](docs/agent-handoff/architecture.md)
- [Session Fork](docs/session-fork/architecture.md)

## 로드맵

1. **Git 작업 공간**: 프로젝트 등록과 복원, 상태, 커밋, 원격 작업, 디프, 이력
2. **Agent CLI 작업 공간**: PTY 터미널, Agent 탐색, 탭과 분할, 프로젝트 전환 후 프로세스 유지
3. **고급 Git**: 부분 스테이징, 그래프, Stash, 병합 편집기, Worktree
4. **안정화와 배포**: 대규모 저장소와 장시간 PTY 프로파일링, 실제 인증 조합 검증, Windows와 Linux 검증

1~3단계의 기능은 구현되어 있습니다. 4단계는 남아 있습니다. 자세한 내용은 [로드맵](docs/roadmap.md)을 참고하세요.
