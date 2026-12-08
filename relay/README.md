# flowdeck-relay

Flowdeck Mac 앱과 휴대폰 브라우저를 Tailscale 없이 잇는 중계 서버다. 프로토콜 계약은 [`docs/mobile-companion/webrtc.md`](../docs/mobile-companion/webrtc.md)에 있다.

하나의 바이너리가 역할별 리스너를 가진다.

| 리스너 | 하는 일 |
| --- | --- |
| `--web` | 모바일 웹 정적 자산(빌드 시 포함)과 `/config.json` |
| `--signal` | `/signal` WebSocket(Mac·휴대폰 우편함, TURN 자격 증명 발급), `/tunnel` WebSocket(미리보기 터널) |
| `--preview` | `<previewId>.<preview-domain>` 요청을 해당 Mac의 터널로 그대로 잇는 TCP 프록시 |

중계 서버는 휴대폰과 Mac 사이의 `data` 내용과 미리보기 HTTP 바이트를 해석하거나 저장하지 않는다. 신뢰는 Mac과 휴대폰의 서명 검증에서만 나온다. TLS는 앞단 프록시(Caddy 등)가 종료하고 중계 서버는 평문을 받는다.

로그에는 시각·역할·결과·`macId` 앞 8자만 남긴다. 메시지 내용, SDP, 토큰, IP, 미리보기 헤더·본문은 남기지 않는다. 로그 수준은 `RUST_LOG`(기본 `info`)로 바꾼다.

## 빌드

```sh
cd relay
cargo build --release   # target/release/flowdeck-relay
cargo test
```

웹 자산(`src/features/mobile-companion/web/`, `node_modules/@xterm`, `src-tauri/icons/icon.png`)을 컴파일 시 포함하므로 저장소 루트에서 `pnpm install`을 먼저 실행한다.

## 플래그

모든 플래그는 `FLOWDECK_RELAY_<이름>` 환경 변수로도 줄 수 있다(예: `--public-web` → `FLOWDECK_RELAY_PUBLIC_WEB`). 둘 다 주면 플래그가 우선한다.

| 플래그 | 설명 |
| --- | --- |
| `--web <IP:port>` | 웹 리스너. `--public-signal`이 필요하다. |
| `--signal <IP:port>` | 시그널링·터널 리스너 |
| `--preview <IP:port>` | 미리보기 리스너. `--preview-domain`이 필요하다. |
| `--public-web <url>` | 모바일 웹의 공개 주소(예 `https://m.example.com`). Mac 설정의 `web`과 같은 값 |
| `--public-signal <url>` | 시그널링 공개 origin(예 `wss://signal.example.com`). `/config.json`과 CSP `connect-src`에 쓴다. 경로 없이 준다. |
| `--preview-domain <domain>` | 미리보기 와일드카드 도메인(예 `preview.example.com`). 생략하면 `/tunnel`과 미리보기 중계를 끈다. |
| `--turn-url <url>` | TURN URL. 여러 번 줄 수 있다(환경 변수는 쉼표로 구분). `--turn-secret-file`이 필요하다. |
| `--turn-secret-file <path>` | coturn `static-auth-secret`과 같은 값을 담은 파일. 앞뒤 공백은 지운다. |
| `--stun-url <url>` | STUN URL. 여러 번 줄 수 있다(환경 변수는 쉼표로 구분). |
| `--trust-proxy` | IP당 연결 상한에 `X-Forwarded-For`의 마지막 값을 쓴다. 앞단 프록시를 거칠 때만 켠다. 환경 변수는 `1`/`true`. |

TURN을 설정하지 않으면 `turn` 요청에 STUN 서버만 돌려주고 Mac의 `ready`에는 `"turn":false`가 간다.

### 상한

- 시그널링 메시지 64 KiB, 연결마다 10초에 60개 토큰 버킷(터널은 텍스트 제어 메시지에만 적용), 첫 메시지 5초, 20초마다 ping, 60초 동안 아무것도(pong 포함) 오지 않으면 종료
- `macId`당 휴대폰 16개, IP당 동시 WebSocket 32개, `macId`당 TURN 요청 분당 30회
- Mac당 미리보기 노출 8개, 터널 DATA 16 KiB, 스트림당 수신 버퍼 256 KiB
- 미리보기 요청 헤더 16 KiB(넘으면 431), 헤더 수신 10초

## 배포 예시 (Caddy + coturn)

DNS:

- `m.example.com` → 서버
- `signal.example.com` → 서버
- `*.preview.example.com` → 서버 (와일드카드 인증서에는 DNS-01 챌린지가 필요하다. Caddy용 DNS 공급자 모듈을 넣어 빌드한다.)
- `turn.example.com` → 서버

중계 서버(systemd 등):

```sh
flowdeck-relay \
  --web 127.0.0.1:8080 \
  --signal 127.0.0.1:8081 \
  --preview 127.0.0.1:8082 \
  --public-web https://m.example.com \
  --public-signal wss://signal.example.com \
  --preview-domain preview.example.com \
  --turn-url 'turn:turn.example.com:3478?transport=udp' \
  --turn-url 'turns:turn.example.com:5349' \
  --turn-secret-file /etc/flowdeck/turn-secret \
  --stun-url stun:turn.example.com:3478 \
  --trust-proxy
```

`Caddyfile`:

```caddyfile
m.example.com {
	reverse_proxy 127.0.0.1:8080
}

signal.example.com {
	# Caddy는 WebSocket 업그레이드를 자동으로 전달한다.
	reverse_proxy 127.0.0.1:8081
}

*.preview.example.com {
	tls {
		dns cloudflare {env.CLOUDFLARE_API_TOKEN}
	}
	reverse_proxy 127.0.0.1:8082 {
		# 미리보기 리스너는 연결의 첫 요청 Host로 터널을 고른다.
		# 서로 다른 미리보기 호스트의 요청이 한 업스트림 연결을 같이 쓰지 않도록 keepalive를 끈다.
		transport http {
			keepalive off
		}
	}
}
```

웹 호스팅과 시그널링을 다른 서버나 배포 권한으로 나누려면 각 서버에서 필요한 리스너만 켠다(예: 웹 서버는 `--web`과 `--public-signal`만).

coturn(`/etc/turnserver.conf`):

```conf
listening-port=3478
tls-listening-port=5349
cert=/etc/letsencrypt/live/turn.example.com/fullchain.pem
pkey=/etc/letsencrypt/live/turn.example.com/privkey.pem
realm=turn.example.com
fingerprint

# flowdeck-relay --turn-secret-file 과 같은 값
use-auth-secret
static-auth-secret=CHANGE_ME_LONG_RANDOM

# 남용 방지
total-quota=100
user-quota=4
max-bps=1000000
no-multicast-peers
no-cli

# 사설·예약 대역으로의 중계 금지
denied-peer-ip=0.0.0.0-0.255.255.255
denied-peer-ip=10.0.0.0-10.255.255.255
denied-peer-ip=100.64.0.0-100.127.255.255
denied-peer-ip=127.0.0.0-127.255.255.255
denied-peer-ip=169.254.0.0-169.254.255.255
denied-peer-ip=172.16.0.0-172.31.255.255
denied-peer-ip=192.0.0.0-192.0.0.255
denied-peer-ip=192.168.0.0-192.168.255.255
denied-peer-ip=198.18.0.0-198.19.255.255
denied-peer-ip=240.0.0.0-255.255.255.255
denied-peer-ip=::1
denied-peer-ip=fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
denied-peer-ip=fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff
```

TURN 자격 증명은 coturn REST 방식이다. `username = "<만료 unix 초>:<macId 앞 16자>"`, `credential = base64(HMAC-SHA1(secret, username))`, 수명 10분.

## 로컬 테스트 (TLS 없음)

```sh
cd relay
cargo run -- \
  --web 127.0.0.1:8080 \
  --signal 127.0.0.1:8081 \
  --preview 127.0.0.1:8082 \
  --public-web http://127.0.0.1:8080 \
  --public-signal ws://127.0.0.1:8081 \
  --preview-domain preview.localhost \
  --stun-url stun:stun.l.google.com:19302
```

- 모바일 웹: 같은 Mac의 브라우저에서 `http://127.0.0.1:8080/` (WebCrypto는 보안 컨텍스트가 필요하고 `127.0.0.1`/`localhost`는 보안 컨텍스트로 취급된다.)
- 설정: `curl http://127.0.0.1:8080/config.json`
- 이때 `/config.json`의 `signal`·`tunnel`은 `ws://127.0.0.1:8081/signal`, `ws://127.0.0.1:8081/tunnel`이다.
- 미리보기: 노출된 ID로 `curl -H 'Host: <previewId>.preview.localhost' http://127.0.0.1:8082/`. 노출되지 않은 호스트는 `404`, 노출을 해제한 호스트는 `410`, 터널이 끊긴 호스트는 `502`다. (응답의 `url`은 항상 `https://`이므로 로컬에서는 Host 헤더로 확인한다.)
