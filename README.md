# GitWorkspace

여러 Git 작업 디렉터리에서 변경사항을 확인하고 각 프로젝트의 셸과 AI Agent CLI를 실행하는 데스크톱 앱입니다. Tauri와 시스템 Git을 사용합니다.

## 개발 환경

- Git 2.30 이상, Node.js 24 LTS, pnpm 11, Rust stable 1.92 이상
- macOS에서는 Xcode Command Line Tools를 설치합니다. 다른 플랫폼은 [Tauri 사전 요구사항](https://v2.tauri.app/start/prerequisites/)을 참고하세요.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

상단의 추가 버튼으로 신뢰할 수 있는 저장소를 등록합니다. 등록한 프로젝트의 Git hook, credential helper와 직접 시작한 에이전트는 시스템 사용자 권한으로 실행됩니다. CLI 인증과 데이터 전송은 사용하는 CLI의 설정을 따릅니다. Git에서 대화형 인증이나 서명 입력을 요구하면 프로젝트 터미널에서 명령을 실행할 수 있습니다.

macOS 릴리스 빌드 명령은 로컬 실행용 ad-hoc 서명을 적용합니다. [Tauri macOS 코드 서명](https://v2.tauri.app/distribute/sign/macos/#ad-hoc-signing)

## 검증

```sh
pnpm typecheck
pnpm test
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm tauri build --bundles app -- --locked
```

[아키텍처](docs/architecture.md) · [개발 로드맵](docs/roadmap.md) · [macOS 검증 및 성능](docs/performance.md)
