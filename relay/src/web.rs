use std::{convert::Infallible, sync::Arc, time::Duration};

use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode, body::Bytes, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::json;
use tokio::net::TcpListener;

use crate::config::Config;

macro_rules! web_asset {
    ($path:literal, $type:expr, $file:literal) => {
        (
            $path,
            $type,
            include_bytes!(concat!("../../src/features/mobile-companion/web/", $file)) as &[u8],
        )
    };
}

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const ICON_PATH: &str = "/icon.png";

const ASSETS: &[(&str, &str, &[u8])] = &[
    web_asset!("/", "text/html; charset=utf-8", "index.html"),
    web_asset!("/app.js", JS, "app.js"),
    web_asset!("/chat.js", JS, "chat.js"),
    web_asset!("/terminal.js", JS, "terminal.js"),
    web_asset!("/push.js", JS, "push.js"),
    web_asset!("/preview.js", JS, "preview.js"),
    web_asset!("/git.js", JS, "git.js"),
    web_asset!("/rtc.js", JS, "rtc.js"),
    web_asset!("/app.css", CSS, "app.css"),
    web_asset!("/sw.js", JS, "sw.js"),
    web_asset!(
        "/manifest.webmanifest",
        "application/manifest+json; charset=utf-8",
        "manifest.webmanifest"
    ),
    (
        "/xterm.js",
        JS,
        include_bytes!("../../node_modules/@xterm/xterm/lib/xterm.js"),
    ),
    (
        "/xterm-fit.js",
        JS,
        include_bytes!("../../node_modules/@xterm/addon-fit/lib/addon-fit.js"),
    ),
    (
        "/xterm.css",
        CSS,
        include_bytes!("../../node_modules/@xterm/xterm/css/xterm.css"),
    ),
    (
        ICON_PATH,
        "image/png",
        include_bytes!("../../src-tauri/icons/icon.png"),
    ),
];

struct Site {
    csp: String,
    config_json: Bytes,
}

impl Site {
    fn new(config: &Config) -> Self {
        let signal = config
            .public_signal
            .as_deref()
            .expect("--web requires --public-signal");
        // The mobile page frames previews; without frame-src, default-src 'none' would block them.
        let frames = config
            .preview_domain
            .as_ref()
            .map(|domain| format!("; frame-src https://*.{domain}"))
            .unwrap_or_default();
        Self {
            csp: format!(
                "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; connect-src 'self' {signal}; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'{frames}"
            ),
            config_json: Bytes::from(
                json!({
                    "v": 1,
                    "signal": format!("{signal}/signal"),
                    "tunnel": format!("{signal}/tunnel"),
                    "previewDomain": config.preview_domain,
                })
                .to_string(),
            ),
        }
    }

    fn respond(&self, method: &Method, path: &str) -> Response<Full<Bytes>> {
        if method != Method::GET && method != Method::HEAD {
            return self.build(
                StatusCode::METHOD_NOT_ALLOWED,
                "text/plain; charset=utf-8",
                "no-store",
                Bytes::new(),
            );
        }
        if path == "/config.json" {
            return self.build(
                StatusCode::OK,
                "application/json; charset=utf-8",
                "no-store",
                self.config_json.clone(),
            );
        }
        let path = if path == "/index.html" { "/" } else { path };
        match ASSETS.iter().find(|(asset, _, _)| *asset == path) {
            Some((_, content_type, body)) => {
                let cache = if path == ICON_PATH {
                    "public, max-age=86400"
                } else {
                    "no-store"
                };
                self.build(
                    StatusCode::OK,
                    content_type,
                    cache,
                    Bytes::from_static(body),
                )
            }
            None => self.build(
                StatusCode::NOT_FOUND,
                "text/plain; charset=utf-8",
                "no-store",
                Bytes::from_static(b"Not Found\n"),
            ),
        }
    }

    fn build(
        &self,
        status: StatusCode,
        content_type: &str,
        cache: &str,
        body: Bytes,
    ) -> Response<Full<Bytes>> {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, cache)
            .header(header::CONTENT_SECURITY_POLICY, &self.csp)
            .header("cross-origin-resource-policy", "same-origin")
            .header("referrer-policy", "no-referrer")
            .header("x-content-type-options", "nosniff")
            .header("x-frame-options", "DENY")
            .body(Full::new(body))
            .expect("valid web response")
    }
}

pub async fn serve(listener: TcpListener, config: Arc<Config>) {
    let site = Arc::new(Site::new(&config));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let site = Arc::clone(&site);
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let response = site.respond(request.method(), request.uri().path());
                async move { Ok::<_, Infallible>(response) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}
