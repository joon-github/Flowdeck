use std::{fs, net::SocketAddr};

pub const USAGE: &str = "\
flowdeck-relay: Flowdeck mobile web, signaling and preview tunnel relay

Flags (each also readable from FLOWDECK_RELAY_<NAME>, e.g. FLOWDECK_RELAY_PUBLIC_WEB):
  --web <addr>                mobile web assets and /config.json
  --signal <addr>             /signal and /tunnel WebSocket endpoints
  --preview <addr>            preview proxy for <previewId>.<preview-domain>
  --public-web <url>          public HTTPS origin of the mobile web
  --public-signal <url>       public wss:// origin of the signal listener
  --preview-domain <domain>   preview wildcard domain; omit to disable preview relay
  --turn-url <url>            TURN server URL (repeatable; env is comma-separated)
  --turn-secret-file <path>   coturn static-auth-secret file
  --stun-url <url>            STUN server URL (repeatable; env is comma-separated)
  --trust-proxy               use the last X-Forwarded-For hop as the client IP
";

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub web: Option<SocketAddr>,
    pub signal: Option<SocketAddr>,
    pub preview: Option<SocketAddr>,
    pub public_web: Option<String>,
    pub public_signal: Option<String>,
    pub preview_domain: Option<String>,
    pub turn_urls: Vec<String>,
    pub turn_secret: Option<Vec<u8>>,
    pub stun_urls: Vec<String>,
    pub trust_proxy: bool,
}

#[derive(Default)]
struct Raw {
    web: Option<String>,
    signal: Option<String>,
    preview: Option<String>,
    public_web: Option<String>,
    public_signal: Option<String>,
    preview_domain: Option<String>,
    turn_urls: Vec<String>,
    turn_secret_file: Option<String>,
    stun_urls: Vec<String>,
    trust_proxy: bool,
}

const VALUE_FLAGS: [&str; 9] = [
    "web",
    "signal",
    "preview",
    "public-web",
    "public-signal",
    "preview-domain",
    "turn-url",
    "turn-secret-file",
    "stun-url",
];

impl Raw {
    fn set(&mut self, name: &str, value: String) {
        match name {
            "web" => self.web = Some(value),
            "signal" => self.signal = Some(value),
            "preview" => self.preview = Some(value),
            "public-web" => self.public_web = Some(value),
            "public-signal" => self.public_signal = Some(value),
            "preview-domain" => self.preview_domain = Some(value),
            "turn-url" => self.turn_urls.push(value),
            "turn-secret-file" => self.turn_secret_file = Some(value),
            "stun-url" => self.stun_urls.push(value),
            _ => unreachable!("flag names come from VALUE_FLAGS"),
        }
    }
}

fn env_name(flag: &str) -> String {
    format!(
        "FLOWDECK_RELAY_{}",
        flag.replace('-', "_").to_ascii_uppercase()
    )
}

fn list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Config {
    /// Command-line flags win over environment variables of the same name.
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let mut raw = Raw::default();
        for flag in VALUE_FLAGS {
            let Some(value) = env(&env_name(flag)).filter(|value| !value.trim().is_empty()) else {
                continue;
            };
            if matches!(flag, "turn-url" | "stun-url") {
                for item in list(&value) {
                    raw.set(flag, item);
                }
            } else {
                raw.set(flag, value.trim().to_owned());
            }
        }
        raw.trust_proxy = env(&env_name("trust-proxy"))
            .is_some_and(|value| matches!(value.trim(), "1" | "true" | "yes"));

        let mut cli_lists = (false, false);
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "-h" || arg == "--help" {
                return Err(USAGE.to_owned());
            }
            let Some(flag) = arg.strip_prefix("--") else {
                return Err(format!("unexpected argument: {arg}\n\n{USAGE}"));
            };
            if flag == "trust-proxy" {
                raw.trust_proxy = true;
                continue;
            }
            let (name, value) = match flag.split_once('=') {
                Some((name, value)) => (name, value.to_owned()),
                None => (
                    flag,
                    args.next()
                        .ok_or_else(|| format!("--{flag} needs a value"))?,
                ),
            };
            if !VALUE_FLAGS.contains(&name) {
                return Err(format!("unknown flag: --{name}\n\n{USAGE}"));
            }
            match name {
                "turn-url" if !cli_lists.0 => {
                    cli_lists.0 = true;
                    raw.turn_urls.clear();
                }
                "stun-url" if !cli_lists.1 => {
                    cli_lists.1 = true;
                    raw.stun_urls.clear();
                }
                _ => {}
            }
            raw.set(name, value);
        }
        Self::validate(raw)
    }

    fn validate(raw: Raw) -> Result<Self, String> {
        let addr = |value: Option<String>, flag: &str| {
            value
                .map(|value| {
                    value
                        .parse::<SocketAddr>()
                        .map_err(|_| format!("--{flag} must be an IP:port address"))
                })
                .transpose()
        };
        let turn_secret = raw
            .turn_secret_file
            .map(|path| {
                let text = fs::read_to_string(&path)
                    .map_err(|error| format!("cannot read --turn-secret-file: {error}"))?;
                let secret = text.trim();
                if secret.is_empty() {
                    return Err("--turn-secret-file is empty".to_owned());
                }
                Ok(secret.as_bytes().to_vec())
            })
            .transpose()?;
        let config = Self {
            web: addr(raw.web, "web")?,
            signal: addr(raw.signal, "signal")?,
            preview: addr(raw.preview, "preview")?,
            public_web: raw
                .public_web
                .map(|url| url.trim_end_matches('/').to_owned()),
            public_signal: raw
                .public_signal
                .map(|url| signal_origin(&url))
                .transpose()?,
            preview_domain: raw
                .preview_domain
                .map(|domain| preview_domain(&domain))
                .transpose()?,
            turn_urls: raw.turn_urls,
            turn_secret,
            stun_urls: raw.stun_urls,
            trust_proxy: raw.trust_proxy,
        };
        if config.web.is_none() && config.signal.is_none() && config.preview.is_none() {
            return Err(format!(
                "enable at least one of --web, --signal, --preview\n\n{USAGE}"
            ));
        }
        if config.web.is_some() && config.public_signal.is_none() {
            return Err("--web needs --public-signal".to_owned());
        }
        if config.preview.is_some() && config.preview_domain.is_none() {
            return Err("--preview needs --preview-domain".to_owned());
        }
        if !config.turn_urls.is_empty() && config.turn_secret.is_none() {
            return Err("--turn-url needs --turn-secret-file".to_owned());
        }
        Ok(config)
    }

    pub fn turn_enabled(&self) -> bool {
        !self.turn_urls.is_empty() && self.turn_secret.is_some()
    }
}

fn signal_origin(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let host = url
        .strip_prefix("wss://")
        .or_else(|| url.strip_prefix("ws://"))
        .ok_or("--public-signal must start with wss:// or ws://")?;
    if host.is_empty() || host.contains(['/', '?', '#', ' ', '@']) {
        return Err("--public-signal must be an origin without a path".to_owned());
    }
    Ok(url.to_owned())
}

fn preview_domain(domain: &str) -> Result<String, String> {
    let domain = domain.trim().trim_matches('.').to_ascii_lowercase();
    let valid = !domain.is_empty()
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if valid {
        Ok(domain)
    } else {
        Err("--preview-domain must be a DNS name like preview.example.com".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(args: &[&str], env: &[(&str, &str)]) -> Result<Config, String> {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        Config::parse(args.iter().map(|arg| arg.to_string()), |key| {
            env.get(key).cloned()
        })
    }

    #[test]
    fn flags_override_env_and_lists_repeat() {
        let config = parse(
            &[
                "--web",
                "127.0.0.1:8080",
                "--stun-url=stun:a:3478",
                "--stun-url",
                "stun:b:3478",
                "--trust-proxy",
            ],
            &[
                ("FLOWDECK_RELAY_WEB", "127.0.0.1:9999"),
                ("FLOWDECK_RELAY_PUBLIC_SIGNAL", "wss://signal.example.com/"),
                ("FLOWDECK_RELAY_STUN_URL", "stun:c:1, stun:d:2"),
                ("FLOWDECK_RELAY_PREVIEW_DOMAIN", "Preview.Example.com"),
            ],
        )
        .unwrap();
        assert_eq!(config.web, Some("127.0.0.1:8080".parse().unwrap()));
        assert_eq!(
            config.public_signal.as_deref(),
            Some("wss://signal.example.com")
        );
        assert_eq!(config.stun_urls, ["stun:a:3478", "stun:b:3478"]);
        assert_eq!(
            config.preview_domain.as_deref(),
            Some("preview.example.com")
        );
        assert!(config.trust_proxy);
    }

    #[test]
    fn env_lists_are_comma_separated() {
        let config = parse(
            &["--signal", "127.0.0.1:0"],
            &[("FLOWDECK_RELAY_STUN_URL", "stun:c:1, stun:d:2")],
        )
        .unwrap();
        assert_eq!(config.stun_urls, ["stun:c:1", "stun:d:2"]);
        assert!(!config.turn_enabled());
    }

    #[test]
    fn rejects_incomplete_configs() {
        assert!(parse(&[], &[]).is_err());
        assert!(parse(&["--web", "127.0.0.1:1"], &[]).is_err());
        assert!(parse(&["--preview", "127.0.0.1:1"], &[]).is_err());
        assert!(parse(&["--signal", "127.0.0.1:1", "--turn-url", "turn:x"], &[]).is_err());
        assert!(
            parse(
                &[
                    "--web",
                    "127.0.0.1:1",
                    "--public-signal",
                    "https://x.example.com"
                ],
                &[]
            )
            .is_err()
        );
        assert!(parse(&["--bogus", "1"], &[]).is_err());
    }
}
