use super::*;

#[test]
fn lists_loopback_listeners_once_and_skips_flowdeck_and_system_ports() {
    let output = "p100\ncnode\nf21\nn[::1]:5173\nf22\nn127.0.0.1:5173\n\
                  p200\ncpython3.12\nf3\nn*:8000\n\
                  p300\ncpostgres\nf5\nn192.168.0.4:5432\n\
                  p400\ncsshd\nf6\nn*:22\n\
                  p500\ncflowdeck\nf7\nn127.0.0.1:37645\n\
                  p600\ncnext-server\nf8\nn[::1]:3000\n";
    let found = parse_listeners(output, &[37645]);
    assert_eq!(
        found,
        [
            Listening { port: 5173, address: IpAddr::V4(Ipv4Addr::LOCALHOST), pid: 100, command: "node".into() },
            Listening { port: 8000, address: IpAddr::V4(Ipv4Addr::LOCALHOST), pid: 200, command: "python3.12".into() },
            Listening { port: 3000, address: IpAddr::V6(Ipv6Addr::LOCALHOST), pid: 600, command: "next-server".into() },
        ]
    );
}

#[test]
fn forwards_as_localhost_without_flowdecks_cookie_or_tailscale_identity() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "mac.example.ts.net:15173".parse().unwrap());
    headers.insert(header::COOKIE, format!("theme=dark; {COOKIE}=secret; sid=1").parse().unwrap());
    headers.insert("tailscale-user-login", "owner@example.com".parse().unwrap());
    headers.insert("tailscale-user-name", "Owner".parse().unwrap());
    headers.insert("x-forwarded-proto", "https".parse().unwrap());
    forward_headers(&mut headers, 5173);
    assert_eq!(headers[header::HOST], "localhost:5173");
    assert_eq!(headers[header::COOKIE], "theme=dark; sid=1");
    assert!(headers.get("tailscale-user-login").is_none() && headers.get("tailscale-user-name").is_none());
    assert_eq!(headers["x-forwarded-proto"], "https");

    let mut same_page = HeaderMap::new();
    same_page.insert(header::HOST, "mac.example.ts.net:15173".parse().unwrap());
    same_page.insert("x-forwarded-host", "mac.example.ts.net:15173".parse().unwrap());
    same_page.insert(header::ORIGIN, "https://mac.example.ts.net:15173".parse().unwrap());
    same_page.insert(header::REFERER, "https://mac.example.ts.net:15173/ok/tosslab?tab=1".parse().unwrap());
    forward_headers(&mut same_page, 4100);
    assert_eq!(same_page[header::ORIGIN], "http://localhost:4100", "the preview's own page counts as the app's");
    assert_eq!(same_page["x-forwarded-host"], "localhost:4100");
    assert_eq!(same_page[header::REFERER], "http://localhost:4100/ok/tosslab?tab=1");

    let mut other_site = HeaderMap::new();
    other_site.insert(header::HOST, "mac.example.ts.net:15173".parse().unwrap());
    other_site.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    other_site.insert(header::REFERER, "https://mac.example.ts.net:15173.evil.example/".parse().unwrap());
    forward_headers(&mut other_site, 4100);
    assert_eq!(other_site[header::ORIGIN], "https://evil.example", "another site keeps its own origin");
    assert_eq!(other_site[header::REFERER], "https://mac.example.ts.net:15173.evil.example/");

    let mut only_ours = HeaderMap::new();
    only_ours.insert(header::COOKIE, format!("{COOKIE}=secret").parse().unwrap());
    forward_headers(&mut only_ours, 5173);
    assert!(only_ours.get(header::COOKIE).is_none());
}

#[test]
fn keeps_redirects_to_the_local_address_on_the_preview() {
    for (location, expected) in [
        ("http://localhost:5173/login?next=/", "/login?next=/"),
        ("http://127.0.0.1:5173", "/"),
        ("https://accounts.example.com/auth", "https://accounts.example.com/auth"),
        ("http://localhost:3000/other-app", "http://localhost:3000/other-app"),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::LOCATION, location.parse().unwrap());
        rewrite_location(&mut headers, 5173);
        assert_eq!(headers[header::LOCATION], expected, "{location}");
    }
}

fn paired_previews() -> (Arc<Previews>, Arc<Mutex<Access>>) {
    let mut access = Access::new(37645);
    access.set_origin(Some("https://mac.example.ts.net:8443".into()));
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "127.0.0.1:37645".parse().unwrap());
    headers.insert("x-forwarded-host", "mac.example.ts.net:8443".parse().unwrap());
    headers.insert("x-forwarded-proto", "https".parse().unwrap());
    headers.insert("tailscale-user-login", "owner@example.com".parse().unwrap());
    let phone = access.browser(&headers).unwrap();
    let code = access.rotate().code.clone();
    access.pair(&phone, &code).unwrap();
    access.set_preview(true).unwrap();
    let access = Arc::new(Mutex::new(access));
    (Arc::new(Previews::new(OsString::new(), access.clone(), 37645)), access)
}

#[test]
fn entry_codes_work_once_for_their_own_preview() {
    let (previews, _) = paired_previews();
    let entry = previews.entry(5173, "https://mac.example.ts.net:15173", false).0;
    let code = entry.rsplit_once("code=").unwrap().1.to_owned();
    assert!(entry.starts_with(&format!("https://mac.example.ts.net:15173{ENTER_PATH}?code=")));
    assert!(!previews.redeem(3000, &code, None), "not for another preview");
    let newer = previews.entry(5173, "https://mac.example.ts.net:15173", false).0;
    assert!(previews.redeem(5173, &code, None), "a link issued earlier still works while the phone opens it");
    assert!(!previews.redeem(5173, &code, None), "single use");
    let newer = newer.rsplit_once("code=").unwrap().1.to_owned();
    assert!(previews.redeem(5173, &newer, None));
    for _ in 0..MAX_CODES + 5 {
        previews.entry(5173, "https://mac.example.ts.net:15173", false);
    }
    assert_eq!(previews.codes.lock().unwrap().len(), MAX_CODES, "outstanding codes are capped");
}

async fn request(port: u16, raw: String) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    stream.write_all(raw.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match timeout(Duration::from_secs(3), stream.read(&mut buffer)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(read)) => {
                response.extend_from_slice(&buffer[..read]);
                if raw.contains("Upgrade") && response.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Ok(Err(_)) => break,
        }
    }
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test]
async fn proxies_the_paired_phone_to_the_dev_server_including_websockets() {
    // A tiny upstream that echoes the request head, redirects /old, and accepts upgrades.
    let upstream = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = upstream.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = upstream.accept().await else { return };
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") && socket.read_exact(&mut byte).await.is_ok() {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                if head.to_ascii_lowercase().contains("upgrade: websocket") {
                    socket.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
                    let mut data = [0; 4];
                    socket.read_exact(&mut data).await.unwrap();
                    socket.write_all(&data).await.unwrap();
                    return;
                }
                let body = if head.starts_with("GET /old") { String::new() } else { head.clone() };
                let location = if head.starts_with("GET /old") { "Location: http://localhost:".to_owned() + &port.to_string() + "/new\r\n" } else { String::new() };
                let status = if location.is_empty() { "200 OK" } else { "302 Found" };
                let reply = format!("HTTP/1.1 {status}\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                socket.write_all(reply.as_bytes()).await.unwrap();
            });
        }
    });

    let (previews, _) = paired_previews();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let proxy_port = listener.local_addr().unwrap().port();
    let serve = tokio::process::Command::new("/bin/sleep").arg("30").kill_on_drop(true).spawn().unwrap();
    let task = tokio::spawn(proxy(listener, Arc::downgrade(&previews), port, IpAddr::V4(Ipv4Addr::LOCALHOST)));
    previews.open.lock().unwrap().insert(port, Open {
        url: "https://mac.example.ts.net:15173".into(),
        address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        command: "node".into(),
        name: "web".into(),
        _serve: Some(serve),
        relay: None,
        proxy: task,
    });
    let identity = "Host: mac.example.ts.net:15173\r\nTailscale-User-Login: owner@example.com\r\n";

    let blocked = request(proxy_port, format!("GET / HTTP/1.1\r\n{identity}Connection: close\r\n\r\n")).await;
    assert!(blocked.starts_with("HTTP/1.1 403"), "{blocked}");

    let entry = previews.entry(port, "https://mac.example.ts.net:15173", false).0;
    let path = &entry["https://mac.example.ts.net:15173".len()..];
    let stranger = request(proxy_port, format!("GET {path} HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: other@example.com\r\nConnection: close\r\n\r\n")).await;
    assert!(stranger.starts_with("HTTP/1.1 403"), "another Tailscale user cannot redeem the code: {stranger}");
    let entry = previews.entry(port, "https://mac.example.ts.net:15173", false).0;
    let path = &entry["https://mac.example.ts.net:15173".len()..];
    let entered = request(proxy_port, format!("GET {path} HTTP/1.1\r\n{identity}Connection: close\r\n\r\n")).await;
    assert!(entered.starts_with("HTTP/1.1 303"), "{entered}");
    let cookie = entered
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .and_then(|value| value.split(';').next())
        .unwrap()
        .to_owned();
    assert!(cookie.starts_with(&format!("{COOKIE}=")));
    assert!(entered.contains("HttpOnly; Secure"));
    assert!(entered.contains("location: /\r\n"), "{entered}");

    // A signed-in phone lands on the path it asked for, and only on a path of this preview.
    for (next, landing) in [
        ("%2Fadmin%2Fusers%3Ftab%3D2", "/admin/users?tab=2"),
        ("%2F%2Fevil.example%2F", "/"),
        ("https%3A%2F%2Fevil.example%2F", "/"),
        ("%2F%5Cevil.example", "/"),
    ] {
        let entry = previews.entry(port, "https://mac.example.ts.net:15173", false).0;
        let path = &entry["https://mac.example.ts.net:15173".len()..];
        let landed = request(proxy_port, format!("GET {path}&next={next} HTTP/1.1\r\n{identity}Cookie: {cookie}\r\nConnection: close\r\n\r\n")).await;
        assert!(landed.contains(&format!("location: {landing}\r\n")), "{next}: {landed}");
    }

    let page = request(proxy_port, format!("GET /app HTTP/1.1\r\n{identity}Cookie: theme=dark; {cookie}\r\nConnection: close\r\n\r\n")).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains(&format!("host: localhost:{port}")), "{page}");
    assert!(page.contains("cookie: theme=dark") && !page.contains(COOKIE), "{page}");
    assert!(!page.to_ascii_lowercase().contains("tailscale-user-login"), "{page}");

    let redirect = request(proxy_port, format!("GET /old HTTP/1.1\r\n{identity}Cookie: {cookie}\r\nConnection: close\r\n\r\n")).await;
    assert!(redirect.contains("location: /new"), "{redirect}");

    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy_port)).await.unwrap();
    socket
        .write_all(format!("GET /hmr HTTP/1.1\r\n{identity}Cookie: {cookie}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
    socket.write_all(b"ping").await.unwrap();
    let mut echoed = [0; 4];
    timeout(Duration::from_secs(3), socket.read_exact(&mut echoed)).await.unwrap().unwrap();
    assert_eq!(&echoed, b"ping");

    previews.close(port);
    timeout(Duration::from_secs(3), async {
        while TcpStream::connect((Ipv4Addr::LOCALHOST, proxy_port)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("closing a preview stops its proxy");
}


// A web server in another process, as the phone sees a dev server started in a terminal.
#[cfg(target_os = "macos")]
async fn spawn_web_server() -> (tokio::process::Child, u16) {
    use tokio::io::AsyncBufReadExt;
    let script = r#"use IO::Socket::INET; $|=1;
my $s = IO::Socket::INET->new(Listen => 5, LocalAddr => '127.0.0.1', LocalPort => 0, ReuseAddr => 1) or die;
print $s->sockport, "\n";
while (my $c = $s->accept) { while (defined(my $l = <$c>)) { last if $l eq "\r\n" } print $c "HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok"; close $c }"#;
    let mut child = tokio::process::Command::new("/usr/bin/perl")
        .args(["-e", script])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut line = String::new();
    tokio::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).await.unwrap();
    (child, line.trim().parse().unwrap())
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn stops_the_listed_web_server_but_never_flowdeck_itself() {
    let (previews, access) = paired_previews();
    let (mut server, port) = spawn_web_server().await;

    access.lock().unwrap().set_preview(false).unwrap();
    assert!(previews.stop(port).await.is_err(), "stopping follows the desktop's preview permission");
    access.lock().unwrap().set_preview(true).unwrap();

    assert_eq!(previews.stop(port).await, Ok(true));
    let status = timeout(Duration::from_secs(3), server.wait()).await.unwrap().unwrap();
    assert!(!status.success(), "the server ended on SIGTERM");
    assert!(previews.stop(port).await.is_err(), "a released port has nothing to stop");

    let own = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let own_port = own.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = own.accept().await {
            let _ = socket.write_all(b"HTTP/1.0 200 OK\r\n\r\n").await;
        }
    });
    let refused = previews.stop(own_port).await.unwrap_err();
    assert!(refused.contains("Flowdeck"), "{refused}");
}

#[tokio::test]
async fn a_relayed_preview_admits_only_the_tab_holding_the_secret() {
    let (previews, access) = paired_previews();
    access.lock().unwrap().set_web(Some("https://m.example.com".into()));
    let dev = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = dev.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = dev.accept().await else { return };
            tokio::spawn(async move {
                let mut buffer = [0; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\napp").await;
            });
        }
    });
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let proxy_port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(proxy(listener, Arc::downgrade(&previews), port, IpAddr::V4(Ipv4Addr::LOCALHOST)));
    let (tunnel, tunnel_task) = crate::mobile_companion::rtc::tunnel::Tunnel::start(
        "ws://127.0.0.1:9/tunnel".into(),
        "preview.test".into(),
        Arc::new(crate::mobile_companion::rtc::Identity::ephemeral()),
    );
    tunnel_task.abort();
    let url = "https://abc.preview.test";
    previews.open.lock().unwrap().insert(port, Open {
        url: url.into(),
        address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        command: "node".into(),
        name: "web".into(),
        _serve: None,
        relay: Some((tunnel, "abc".into())),
        proxy: task,
    });
    let host = "Host: abc.preview.test\r\n";
    let (entry, secret) = previews.entry(port, url, true);
    let secret = secret.unwrap();
    assert!(!entry.contains(&secret), "the secret never travels in the link");
    let code = entry.rsplit_once("code=").unwrap().1.to_owned();
    let path = &entry[url.len()..];

    let page = request(proxy_port, format!("GET {path} HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(!page.contains("set-cookie"), "opening the link alone signs nobody in: {page}");
    assert!(page.contains("data-web=\"https://m.example.com\"") && page.contains(ENTER_SCRIPT));
    let script = request(proxy_port, format!("GET {ENTER_SCRIPT} HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).await;
    assert!(script.contains("flowdeck-preview-ready") && script.contains("window.opener = null"));

    let post = |body: String| request(proxy_port, format!(
        "POST {ENTER_PATH} HTTP/1.1\r\n{host}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    let wrong = post(format!(r#"{{"code":"{code}","secret":"nope"}}"#)).await;
    assert!(wrong.starts_with("HTTP/1.1 403"), "{wrong}");
    let (entry, secret) = previews.entry(port, url, true);
    let code = entry.rsplit_once("code=").unwrap().1.to_owned();
    let missing = request(proxy_port, format!("GET {} HTTP/1.1\r\n{host}Connection: close\r\n\r\n", &entry[url.len()..])).await;
    assert!(!missing.contains("set-cookie"), "the GET link without the secret never redeems");
    let entered = post(format!(r#"{{"code":"{code}","secret":"{}","next":"/admin"}}"#, secret.as_ref().unwrap())).await;
    assert!(entered.starts_with("HTTP/1.1 200"), "{entered}");
    assert!(entered.contains(r#"{"next":"/admin"}"#));
    let cookie = entered.lines().find_map(|line| line.strip_prefix("set-cookie: ")).and_then(|value| value.split(';').next()).unwrap().to_owned();
    let again = post(format!(r#"{{"code":"{code}","secret":"{}"}}"#, secret.unwrap())).await;
    assert!(again.starts_with("HTTP/1.1 403"), "single use: {again}");

    let blocked = request(proxy_port, format!("GET / HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).await;
    assert!(blocked.starts_with("HTTP/1.1 403"), "{blocked}");
    let app = request(proxy_port, format!("GET / HTTP/1.1\r\n{host}Cookie: {cookie}\r\nConnection: close\r\n\r\n")).await;
    assert!(app.starts_with("HTTP/1.1 200") && app.ends_with("app"), "{app}");
}
