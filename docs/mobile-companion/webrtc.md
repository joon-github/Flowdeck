# 모바일 WebRTC 연결 프로토콜

Mac(Flowdeck)과 휴대폰 브라우저를 Tailscale 없이 연결한다. 세 구성 요소가 이 문서를 계약으로 공유한다.

| 구성 요소 | 위치 | 역할 |
| --- | --- | --- |
| 중계 서버 `flowdeck-relay` | `relay/` | 모바일 웹 호스팅, 시그널링, TURN 자격 증명 발급, 미리보기 HTTPS 터널 |
| Mac | `src-tauri/src/mobile_companion/` | 기기 키 등록·승인, WebRTC 응답자, 기존 `/api` 라우트 실행, 미리보기 터널 클라이언트 |
| 휴대폰 웹 | `src/features/mobile-companion/web/` | 기기 키 생성·보관, WebRTC 제안자, `/api` 요청을 DataChannel로 전송 |

중계 서버는 메시지 내용을 해석하지 않는다. 신뢰는 Mac과 휴대폰의 서명 검증에서만 나온다.

## 공통 인코딩

- 이진 값은 패딩 없는 base64url(`b64u`)로 쓴다.
- 키는 P-256 ECDSA. 공개키는 비압축 SEC1 65바이트(`0x04‖X‖Y`, WebCrypto `raw` 형식)의 b64u.
- 서명은 ECDSA-SHA256, IEEE P1363 형식 64바이트(`r‖s`, WebCrypto 기본)의 b64u.
- `macId` = b64u(SHA-256(Mac 공개키 raw)) — 43자. 시그널링 우편함 주소이자 QR의 Mac 지문.
- 서명·HMAC 대상(transcript)은 첫 줄이 문맥 라벨이고 나머지 필드를 `\n`으로 이은 UTF-8 문자열이다. 모든 필드는 줄바꿈이 없는 ASCII다. 숫자는 10진수 문자열.
- nonce는 32바이트 난수의 b64u. 세션 ID·초대 ID·기기 ID는 16바이트 난수의 b64u(22자).
- DTLS 지문 `fp`는 SDP에서 처음 나오는 `a=fingerprint:sha-256 <hex>` 줄의 `<hex>`를 대문자로 정규화한 값(콜론 포함, 예 `AB:CD:…`). 세션 수준과 미디어 수준 중 먼저 나오는 것을 쓴다. 없으면 협상을 거부한다.

## 중계 서버

하나의 바이너리가 역할별 리스너를 가진다. TLS는 앞단 프록시(Caddy 등)가 종료하고 중계 서버는 평문 HTTP를 받는다. 운영 배포에서는 웹 호스팅과 시그널링을 다른 호스트·배포 권한으로 분리할 수 있도록 역할을 플래그로 켠다.

```
flowdeck-relay \
  --web 127.0.0.1:8080            # 모바일 웹 정적 자산 + /config.json
  --signal 127.0.0.1:8081         # /signal(WebSocket), /tunnel(WebSocket)
  --preview 127.0.0.1:8082        # 미리보기 프록시 (와일드카드 호스트)
  --public-web https://m.example.com
  --public-signal wss://signal.example.com
  --preview-domain preview.example.com   # 생략하면 미리보기 중계 끔
  --turn-url turn:turn.example.com:3478?transport=udp --turn-url turns:turn.example.com:5349
  --turn-secret-file /etc/flowdeck/turn-secret   # coturn use-auth-secret 과 같은 값
  --stun-url stun:stun.l.google.com:19302
```

모든 플래그는 같은 이름의 환경 변수(`FLOWDECK_RELAY_WEB` 등)로도 줄 수 있다. 로그에는 시각·역할·결과·`macId` 앞 8자만 남기고 메시지 내용, SDP, 토큰, 미리보기 본문·쿠키·인증 헤더는 남기지 않는다.

### 웹 (`--web`)

- `GET /` `index.html`, 그리고 `app.js chat.js terminal.js push.js preview.js git.js rtc.js app.css sw.js manifest.webmanifest icon.png xterm.js xterm-fit.js xterm.css`. 저장소의 `src/features/mobile-companion/web/`와 `node_modules/@xterm`에서 빌드 시 포함한다.
- `GET /config.json` → `{"v":1,"signal":"wss://signal.example.com/signal","tunnel":"wss://signal.example.com/tunnel","previewDomain":"preview.example.com"|null}`
- 모든 응답: `Cache-Control: no-store`(아이콘 제외), `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, CSP
  `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; connect-src 'self' <public-signal origin>; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`.
- 외부 스크립트는 없다.

### 시그널링 (`/signal`, WebSocket)

텍스트 프레임 하나가 JSON 메시지 하나다. 최대 64 KiB. 연결마다 10초에 60개 토큰 버킷, 초과 시 `{"t":"error","code":"rate-limited"}` 후 종료(1008). 첫 메시지는 5초 안에 와야 한다. 서버가 20초마다 ping한다.

**Mac 연결**

1. Mac → `{"t":"mac-hello","mac":"<Mac 공개키 b64u>"}`
2. 중계 → `{"t":"challenge","nonce":"<b64u>"}`
3. Mac → `{"t":"mac-auth","sig":"<서명>"}` 대상: `flowdeck/relay/mac/v1\n<nonce>`
4. 중계 → `{"t":"ready","macId":"<macId>","turn":true|false}`

같은 `macId`로 새 Mac 연결이 인증되면 이전 연결을 코드 4001로 닫고 교체한다(앱 재시작 복구). 인증 실패는 `{"t":"error","code":"auth"}` 후 종료.

**휴대폰 연결**

1. 휴대폰 → `{"t":"phone-hello","mac":"<macId>"}`
2. 중계 → `{"t":"ready","peer":"<peerId>","online":true|false}`

Mac이 꺼져 있어도 휴대폰 연결은 대기실에 남는다. Mac 인증이 끝나면 대기 중인 휴대폰에 `{"t":"mac-online"}`, Mac 연결이 끊기면 `{"t":"mac-offline"}`을 보낸다. `macId`당 휴대폰 연결은 최대 16개, IP당 동시 WebSocket은 최대 32개.

**전달**

- 휴대폰 → `{"t":"send","data":{…}}` ⇒ Mac에 `{"t":"from","peer":"<peerId>","data":{…}}`. Mac이 없으면 휴대폰에 `{"t":"error","code":"mac-offline"}`.
- Mac → `{"t":"send","peer":"<peerId>","data":{…}}` ⇒ 해당 휴대폰에 `{"t":"from","data":{…}}`. 없으면 Mac에 `{"t":"peer-closed","peer":"<peerId>"}`.
- 휴대폰 연결이 끊기면 Mac에 `{"t":"peer-closed","peer":"<peerId>"}`.
- Mac → `{"t":"turn","peer":"<peerId>"}` ⇒ Mac에 `{"t":"turn","peer":"<peerId>","iceServers":[…]}`. TURN 미설정이면 STUN만. `macId`당 분당 30회 상한.
  TURN 자격 증명은 coturn REST 방식: `username = "<만료 unix 초>:<macId 앞 16자>"`, `credential = b64(HMAC-SHA1(secret, username))`(표준 base64), 수명 10분.
  `iceServers` 형식은 WebRTC 표준 `{"urls":[…],"username"?,"credential"?}`.

### 미리보기 터널 (`/tunnel`, WebSocket)

Mac이 아웃바운드로 연다. 인증은 시그널링 Mac 연결과 같다(`mac-hello`/`challenge`/`mac-auth`, 라벨은 `flowdeck/relay/tunnel/v1\n<nonce>`). 이후:

- 텍스트 프레임(제어 JSON)
  - Mac → `{"t":"expose","id":"<previewId>"}` previewId는 `[a-z0-9]{26}`. 중계는 `<previewId>.<previewDomain>` 호스트를 이 터널에 연결한다. Mac당 최대 8개. 응답 `{"t":"exposed","id":…,"url":"https://<previewId>.<previewDomain>"}`.
  - Mac → `{"t":"unexpose","id":…}` 해당 호스트의 열린 스트림을 모두 닫고 이후 요청은 410.
- 이진 프레임: `[종류 u8][스트림 u32 BE][페이로드]`
  - `1 OPEN`(중계→Mac): 페이로드 = previewId UTF-8. 새 브라우저 TCP 연결.
  - `2 DATA`(양방향): 바이트.
  - `3 CLOSE`(양방향): 페이로드 없음. 반대쪽도 닫는다.
  - DATA 페이로드는 최대 16 KiB. 스트림당 수신 버퍼 256 KiB를 넘기면 해당 스트림을 닫는다.

중계의 `--preview` 리스너는 연결의 첫 요청 헤더(최대 16 KiB)에서 `Host`를 읽어 previewId를 찾고, 읽은 바이트를 포함해 연결 전체를 그대로 터널 스트림으로 보낸다. HTTP를 해석하거나 저장하지 않는다. 노출되지 않은 호스트는 `404`, 터널이 끊긴 호스트는 `502`를 직접 응답한다. Mac 터널이 끊기면 그 Mac의 노출을 모두 지운다.

Mac은 OPEN을 받으면 해당 미리보기의 로컬 프록시(`127.0.0.1:<proxy>`)에 연결해 바이트를 잇는다. 입장 확인·쿠키 제거·Host 재작성은 기존 로컬 프록시가 한다.

## 휴대폰 ↔ Mac 메시지 (시그널링 `data` 안)

### 페어링

QR 링크: `<public-web>/#pair=<b64u(JSON)>`, JSON = `{"v":1,"mac":"<macId>","invite":"<inviteId>","secret":"<b64u 32바이트>"}`. 초대는 5분 만료, 한 번만 소모, 시도 6회 제한. 페이지는 fragment를 읽은 즉시 `history.replaceState`로 지운다.

1. P→M `{"t":"pair-hello","v":1,"invite":inv,"device":"<기기 공개키>","nonce":nP}`
2. M→P `{"t":"pair-challenge","mac":"<Mac 공개키>","nonce":nM,"sig":sigM}`
   `sigM` 대상: `flowdeck/pair/mac/v1\n<inv>\n<Mac 공개키>\n<기기 공개키>\n<nP>\n<nM>`
   휴대폰은 b64u(SHA-256(Mac 공개키)) == QR의 `mac`인지, 서명이 맞는지 확인한다.
3. P→M `{"t":"pair-proof","invite":inv,"proof":hmac,"sig":sigD,"name":"<기기 이름 ≤40자>"}`
   대상 `T = flowdeck/pair/device/v1\n<inv>\n<Mac 공개키>\n<기기 공개키>\n<nP>\n<nM>`
   `proof = b64u(HMAC-SHA256(key = secret 바이트, T))`, `sigD` = 기기 키로 `T` 서명.
4. M→P `{"t":"pair-pending","code":"<확인 코드 6자리>"}` — Mac 화면에도 같은 확인 코드와 기기 이름을 표시하고 사용자의 승인을 기다린다. 확인 코드 = SHA-256(`T`)의 앞 4바이트를 u32 BE로 읽은 값 % 1000000, 6자리 0 채움.
5. 승인: M→P `{"t":"pair-done","deviceId":id,"sig":sig}` 대상 `flowdeck/pair/done/v1\n<inv>\n<deviceId>\n<기기 공개키>\n<nM>`. 거절·만료: `{"t":"error","code":"pair-rejected"}`.

초대는 처음 `pair-proof`를 통과한 기기 하나에 묶인다. 이후 다른 시도는 `invite-busy`, 소모된 초대는 `invite-used`, 만료는 `invite-expired`.

휴대폰은 `{macId, macKey, deviceId, 기기 키쌍(비추출), name}`을 IndexedDB에 저장한다.

### 세션 수립

1. P→M `{"t":"hello","v":1,"device":deviceId,"nonce":nP}`
2. M→P `{"t":"challenge","session":sid,"nonce":nM,"expires":<ms epoch, 60초 뒤>,"proto":1,"iceServers":[…],"directOnly":bool}`
   등록되지 않았거나 철회된 기기: `{"t":"error","code":"unknown-device"}` — 휴대폰은 저장한 등록을 지우고 다시 페어링을 안내한다.
3. P→M `{"t":"offer","session":sid,"sdp":"<offer SDP>","sig":sigD}`
   대상: `flowdeck/session/offer/v1\n<macId>\n<deviceId>\n<sid>\n<expires>\n<nP>\n<nM>\n<proto>\n<fpOffer>`
4. M→P `{"t":"answer","session":sid,"sdp":"<answer SDP>","sig":sigM}`
   대상: `flowdeck/session/answer/v1\n<macId>\n<deviceId>\n<sid>\n<expires>\n<nP>\n<nM>\n<proto>\n<fpOffer>\n<fpAnswer>`
5. 양방향 `{"t":"ice","session":sid,"candidate":{"candidate":…,"sdpMid":…,"sdpMLineIndex":…}}`
6. ICE 재시작: P→M `{"t":"restart","session":sid,"counter":n,"sdp":"<offer>","sig":…}` 대상 `flowdeck/session/restart/v1\n<macId>\n<deviceId>\n<sid>\n<n>\n<fpOffer>`. `n`은 1부터 증가, `fpOffer`는 처음 값과 같아야 한다. M→P `{"t":"restart-answer","session":sid,"counter":n,"sdp":…,"sig":…}` 대상 `flowdeck/session/restart-answer/v1\n<macId>\n<deviceId>\n<sid>\n<n>\n<fpOffer>\n<fpAnswer>`.
7. 종료: `{"t":"bye","session":sid}`

Mac은 `expires`가 지난 offer, 서명·지문 불일치, 알 수 없는 sid를 `{"t":"error","code":"session"}`으로 거부한다. `directOnly`면 `iceServers`에 TURN이 없고, 휴대폰은 TURN 경로를 쓰지 않는다. 직접 경로를 찾지 못하면 연결 실패로 안내한다.

기기 하나에 활성 세션은 하나다. 새 세션이 열리면 같은 기기의 이전 세션을 닫는다. 기기당 `hello`는 분당 20회까지.

## DataChannel

휴대폰이 두 채널을 만든다: `control`(순서 보장·신뢰), `terminal`(순서 보장·신뢰). 터미널 API(`/api/terminal*`)는 `terminal`, 나머지는 `control`로 보낸다. 메시지는 JSON 텍스트, 최대 16 KiB.

### 분할

직렬화한 프레임이 15000바이트를 넘으면 보내는 쪽은 그 문자열을 잘라 `{"t":"part","id":"<분할 ID>","n":i,"of":N,"data":"<조각>"}`(i는 0부터)로 보낸다. 받는 쪽은 모두 모아 원래 프레임으로 처리한다. 진행 중인 분할은 채널당 4개, 총 크기는 휴대폰→Mac 48 MiB, Mac→휴대폰 16 MiB를 넘으면 채널을 닫는다. 보내는 쪽은 `bufferedAmount`가 1 MiB를 넘으면 낮아질 때까지 기다린다.

### 시작

채널 `control`이 열리면 휴대폰이 먼저 보낸다:
`{"t":"resume","run":"<마지막 runId>"|null,"seq":<마지막 순번>}`
Mac 응답:
`{"t":"welcome","run":runId,"seq":현재 순번,"resumed":bool,"device":deviceId,"permissions":{"terminal":bool,"preview":bool},"previewRelay":bool}`
`resumed`가 참이면 이어서 놓친 이벤트를 순서대로 보낸다. 거짓이면(새 실행이거나 버퍼 256개를 넘어 잘림) 휴대폰은 Git 상태, Agent 개요·대화, 터미널 목록, 미리보기 목록을 다시 조회한다.

### 요청·응답

- 요청: `{"t":"req","id":"<uuid>","method":"GET"|"POST","path":"/api/…?…","body":<JSON>|null}`
- 응답: `{"t":"res","id":…,"status":<HTTP 상태>,"body":<JSON>}`
- 이진 응답(첨부 이미지): `{"t":"res","id":…,"status":200,"type":"image/png","base64":"<표준 base64>"}`

경로와 본문은 기존 HTTP API와 같고 Mac은 같은 라우트·권한 검사를 거친다. 페어링(`/api/pair`)과 쿠키는 쓰지 않는다. `/api/disconnect`는 이 기기의 등록을 지운다.

Mac은 실행마다 POST 요청 ID를 최대 512개 기억한다. 같은 ID가 다시 오면 처리 중이면 `409`, 끝났으면 저장한 응답을 그대로 돌려준다. 휴대폰은 연결이 끊긴 POST를 다시 보내지 않고 `uncertain` 오류로 끝낸다. 화면은 "연결이 끊겨 결과를 확인하지 못했습니다. 현재 상태를 확인하세요."를 표시하고 상태를 다시 조회한다.

### 이벤트

Mac → `{"t":"event","run":runId,"seq":n,"kind":"chat"|"permissions"|"revoked","data":{…}?}`
- `chat`: Agent 대화·작업이 바뀌었다(휴대폰은 개요를 다시 읽는다).
- `permissions`: `data = {"terminal":bool,"preview":bool}`.
- `revoked`: 기기가 철회됐다. 이후 채널을 닫는다.

### 경로 보고

휴대폰 → `{"t":"path","kind":"direct"|"relay"}` 선택된 ICE 후보 쌍의 종류(로컬·원격 중 하나라도 `relay`면 `relay`). Mac은 연결 기록에 남긴다.

## Mac 상태와 복구

- `mobile-companion/settings.json`: `{"enabled":bool,"web":"https://m.example.com","directOnly":bool}`. **모바일 연결 중지**는 `enabled=false`를 먼저 저장한다. 앱이 시작될 때 `enabled`면 자동으로 시그널링에 다시 등록한다.
- Mac 키: macOS 키체인(서비스 `Flowdeck Mobile`, 계정 `mac-identity:<앱 데이터 경로 해시>`). 키체인을 쓸 수 없는 환경(테스트)은 `0600` 파일.
- `mobile-companion/devices.json`: 등록 기기 `{id,name,publicKey,addedAt,lastSeenAt,push?}`. 원자적으로 쓴다. 기기 제거는 파일에서 지우고 활성 세션·미리보기를 즉시 닫는다.
- `mobile-companion/connections.json`: 최근 100개 연결 기록 `{at,device,path,result}`.
- 실행 ID는 앱 실행마다 새로 만든다. 터미널 쓰기와 미리보기 허용은 실행마다 꺼진 상태로 시작한다.

### 터미널 출력 구독

롱폴(`/api/terminal/output`) 대신 `terminal` 채널에서 출력을 밀어 받는다.

- P→M `{"t":"watch","id":"<구독 ID>","terminal":"<터미널 ID>","offset":<n>}` 터미널마다 구독 하나. 같은 터미널을 다시 구독하면 이전 구독을 끝낸다.
- M→P `{"t":"output","id":…,"chunk":{…}}` `chunk`는 `/api/terminal/output` 응답과 같은 모양이다. 출력이 생길 때마다 보내고, `status`가 `running`이 아니면 마지막으로 보낸 뒤 구독을 끝낸다.
- M→P `{"t":"output","id":…,"error":{"status":<HTTP 상태>,"message":…}}` 권한이 꺼졌거나 터미널이 없으면 보내고 구독을 끝낸다.
- P→M `{"t":"unwatch","id":…}`
- Mac은 최소 1초마다 터미널 권한 세대를 다시 확인한다. 채널이 닫히면 모든 구독을 끝낸다.

### 미리보기 입장 (중계 모드)

입장 링크만 다른 브라우저로 넘어가도 쓸 수 없도록, 링크에 없는 비밀을 연 탭에만 건넨다.

1. `/api/previews` 목록과 `/api/previews/open` 응답의 열린 서버에 `entry`(코드가 든 링크)와 함께 `secret`(b64u 32바이트)을 준다. `secret`은 DataChannel로만 전달된다.
2. 휴대폰은 `const tab = window.open(entry, '_blank')`로 연다(`noopener` 없이).
3. 입장 페이지(`/__flowdeck/enter?code=…&next=…`, Mac 로컬 프록시가 제공)는 `window.opener`에 `{"type":"flowdeck-preview-ready"}`를 모바일 웹 출처로만 보낸다. opener가 없으면 "Flowdeck 앱의 미리보기에서 다시 여세요"를 표시한다.
4. 휴대폰은 `event.source === tab`이고 `event.origin`이 entry의 출처일 때만 `tab.postMessage({"type":"flowdeck-preview-secret","secret":…}, entry 출처)`로 답한다. 30초 안에 오지 않으면 그만 기다린다.
5. 입장 페이지는 모바일 웹 출처에서 온 메시지만 받아 `POST /__flowdeck/enter`(`{"code":…,"secret":…}`, JSON)를 보낸다. Mac은 코드(1회용, 2분)와 비밀이 맞을 때 미리보기 쿠키를 설정하고 `{"next":"<경로>"}`를 준다.
6. 입장 페이지는 `window.opener = null`로 연결을 끊은 뒤 `location.replace(next)`로 이동한다.

Tailscale 모드는 기존대로 Tailscale 로그인과 코드로 입장한다.

### 여러 Mac

휴대폰은 등록을 `macId`별로 저장하고 마지막으로 쓴 Mac을 기억한다. 새 QR로 페어링하면 등록을 덮어쓰지 않고 추가하며 그 Mac으로 바꾼다. 개발 빌드는 `mobile-companion-dev` 폴더를 따로 써서 키·기기·설정이 설치본과 섞이지 않으므로, 휴대폰에서는 별도의 Mac으로 보인다.

## 구현에서 정한 세부 사항

- **추가 오류 코드.**
  - 시그널링: `too-many-phones`(휴대폰 상한, 이후 1008), `turn-limited`(TURN 요청 상한, 연결 유지), `bad-request`(형식 오류. 인증 전이면 1008로 닫는다).
  - 터널: `preview-taken`(다른 Mac이 쓰는 previewId), `expose-limit`.
- **CSP.** `--preview-domain`이 있으면 웹 CSP에 `frame-src https://*.<previewDomain>`를 더한다. 휴대폰은 WebRTC 모드에서 미리보기를 새 탭으로 연다(아래 "미리보기 입장" 참고).
- **터널.**
  - 인증이 끝나면 `ready`를 보낸다.
  - 같은 `macId`로 새 터널이 오면 이전 터널을 4001로 닫는다.
  - 토큰 버킷은 텍스트 제어 메시지에만 적용한다.
  - 410/502 상태는 1시간 동안 기억한다.
  - 미리보기 요청 헤더가 16 KiB를 넘으면 431로 답한다.
  - Mac 터널이 다시 연결되면 Mac이 열린 미리보기를 다시 `expose`한다.
- **연결 유지.**
  - 중계 서버는 60초 동안 아무 프레임도 받지 못하면 WebSocket을 닫는다.
  - Mac은 시그널링이 끊겨도 이미 열린 DataChannel을 유지한다.
  - Mac은 휴대폰별 메시지를 순서대로 처리한다. 휴대폰이 answer를 받기 전에는 Mac의 ICE 후보를 보내지 않는다.
- **휴대폰.**
  - 데이터 채널이 살아 있으면 `mac-online`/`mac-offline`/`ready`가 와도 세션을 다시 만들지 않는다.
  - 휴대폰은 확인 코드를 직접 계산하고, `pair-pending.code`와 다르면 페어링을 멈춘다.
  - `restart-answer`의 지문은 처음 answer와 같아야 한다.
  - `getStats()`로 경로를 알 수 없으면 `direct`로 보고한다.
  - 연결 전 요청은 20초까지 기다린다.
  - Mac이 401을 주면 등록을 지우고 QR을 다시 안내한다.
- **Mac.** 키는 릴리스 빌드에서만 키체인에 둔다. 개발 빌드는 다시 빌드할 때마다 키체인이 접근 승인을 다시 묻기 때문에 앱 데이터의 `mac-key`(`0600`)를 쓴다.

## 전환 방식

Mac의 **모바일 연결 → 연결 서버 설정**에 모바일 웹 주소를 저장하면 WebRTC 경로를 쓴다. 비워 두면 기존 Tailscale 경로를 쓴다. 빌드 시 `FLOWDECK_MOBILE_WEB`을 주면 그 주소가 기본값이 된다. 두 경로는 같은 `/api` 라우트와 권한 검사(`http::call`, `Caller`)를 공유한다.

## 검증 상태

| 항목 | 방법 | 결과 |
| --- | --- | --- |
| 서명·지문·페어링·분할·이벤트 재개 | Rust 단위 테스트, rtc.js 단위 테스트 | 통과 |
| 중계 서버 시그널링·TURN 자격 증명·터널 | `relay/tests` 실제 소켓 | 통과 |
| Mac ↔ 중계 ↔ webrtc-rs 휴대폰 | `rtc::tests` 페어링, DataChannel `/api`, 중복 요청 ID, 위조 offer, 철회, directOnly | 통과 |
| 미리보기 터널 | `rtc::tests` 중계 서버를 거친 HTTP 왕복과 unexpose 후 차단 | 통과 |
| 실제 브라우저 | Chromium(Playwright)에서 QR 링크 → 확인 코드 → 승인 → 대시보드, 직접 경로. Mac 서비스를 재시작한 뒤 같은 탭이 재페어링 없이 복구됨(`rtc::tests::browser_harness`) | 통과 |
| 터미널 출력 구독 | `rtc::tests` 셸 출력 푸시, 터미널 권한을 끄면 403으로 종료. 휴대폰 쪽은 `terminal.test.js` | 통과 |
| 미리보기 입장 비밀 | `preview::tests`: 링크만으로 쿠키가 발급되지 않음, 잘못된 비밀 거부, 1회용. 휴대폰 쪽 postMessage 출처 확인은 `preview.test.js` | 통과 |
| 기기 이름·승인 알림·여러 Mac | 실제 브라우저에서 입력한 이름이 Mac에 등록됨, Mac 테스트에서 승인 대기 콜백 확인. 여러 Mac은 단위 테스트로만 확인 | 통과 |
| TURN 경로, iPhone Safari·Android Chrome 실기기, 셀룰러, 운영 배포, Vite·Next.js HMR, 실제 브라우저에서 미리보기 입장 탭 간 postMessage, 실제 브라우저 터미널 화면 | — | **미검증**. 실기기와 배포 환경이 필요하다 |
