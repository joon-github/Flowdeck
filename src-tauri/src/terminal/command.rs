use portable_pty::CommandBuilder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalKind {
    Shell,
    Cursor,
    Codex,
    Claude,
    Opencode,
    Custom,
}

impl TerminalKind {
    pub fn is_agent(self) -> bool {
        matches!(self, Self::Claude | Self::Codex | Self::Cursor | Self::Opencode)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Shell => "셸",
            Self::Cursor => "Cursor Agent",
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Opencode => "OpenCode",
            Self::Custom => "사용자 명령",
        }
    }

    fn executables(self) -> &'static [&'static str] {
        match self {
            // `agent` is the newer name, but other tools use it too; the Cursor-specific one comes first.
            Self::Cursor => &["cursor-agent", "agent"],
            Self::Codex => &["codex"],
            Self::Claude => &["claude"],
            Self::Opencode => &["opencode"],
            _ => &[],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandConfiguration {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDetection {
    pub kind: TerminalKind,
    pub command: String,
    pub installed: bool,
}

fn resolve_executable(command: &str, path_env: &OsStr, cwd: &Path) -> Option<OsString> {
    if command.is_empty() {
        return None;
    }
    let path = Path::new(command);
    if !path.is_absolute() && path.file_name() != Some(path.as_os_str()) {
        return None;
    }
    which::which_in(command, Some(path_env), cwd)
        .ok()
        .map(std::path::PathBuf::into_os_string)
}

pub(crate) fn agent_executable(
    kind: TerminalKind,
    configured: &str,
    path_env: &OsStr,
    cwd: &Path,
) -> Option<(OsString, String)> {
    let override_command = [configured];
    let names = if configured.is_empty() { kind.executables() } else { &override_command };
    names.iter().find_map(|name| {
        resolve_executable(name, path_env, cwd).map(|program| (program, (*name).to_owned()))
    })
}

pub fn detect_agents(
    path_env: &OsStr,
    configurations: &HashMap<TerminalKind, CommandConfiguration>,
) -> Vec<AgentDetection> {
    let cwd = std::env::current_dir().unwrap_or_default();
    [
        TerminalKind::Cursor,
        TerminalKind::Codex,
        TerminalKind::Claude,
        TerminalKind::Opencode,
    ]
    .map(|kind| {
        let configured = configurations.get(&kind).map_or("", |config| config.command.trim());
        let resolved = agent_executable(kind, configured, path_env, &cwd);
        let installed = resolved.is_some();
        let command = resolved.map_or_else(
            || if configured.is_empty() { kind.executables()[0].to_owned() } else { configured.to_owned() },
            |(_, name)| name,
        );
        AgentDetection { kind, command, installed }
    })
    .into_iter()
    .collect()
}

pub(super) fn prepare(
    cwd: &Path,
    path_env: &OsStr,
    kind: TerminalKind,
    configuration: Option<CommandConfiguration>,
) -> Result<(CommandBuilder, String, String), String> {
    let (program, display, args) = if kind == TerminalKind::Shell {
        #[cfg(unix)]
        let (name, args) = (
            std::env::var_os("SHELL").unwrap_or_else(|| OsString::from("/bin/sh")),
            vec!["-l".to_string()],
        );
        #[cfg(windows)]
        let (name, args) = (
            std::env::var_os("COMSPEC").unwrap_or_else(|| OsString::from("cmd.exe")),
            Vec::new(),
        );
        let display = name.to_string_lossy().into_owned();
        (name, display, args)
    } else {
        let configuration = configuration.unwrap_or_else(|| CommandConfiguration {
            command: String::new(),
            args: Vec::new(),
        });
        let command = configuration.command.trim();
        if command.len() > 4096
            || configuration.args.len() > 128
            || configuration.args.iter().map(String::len).sum::<usize>() > 32 * 1024
            || configuration.args.iter().any(|argument| argument.contains('\0'))
        {
            return Err("실행 파일이나 인수의 형식이 올바르지 않습니다.".into());
        }
        let (program, display) = agent_executable(kind, command, path_env, cwd).ok_or_else(|| {
            if command.is_empty() { format!("{} 실행 파일을 찾을 수 없습니다.", kind.title()) }
            else { format!("실행 파일을 찾을 수 없습니다. {command}") }
        })?;
        (program, display, configuration.args)
    };

    let title = if matches!(kind, TerminalKind::Shell | TerminalKind::Custom) {
        Path::new(&program).file_name().map_or_else(
            || kind.title().into(),
            |file| file.to_string_lossy().into_owned(),
        )
    } else {
        kind.title().to_owned()
    };
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.cwd(cwd);
    command.env("PATH", path_env);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    for (key, value) in utf8_locale(
        std::env::var("LANG").ok().as_deref(),
        std::env::var("LC_CTYPE").ok().as_deref(),
        std::env::var("LC_ALL").ok().as_deref(),
    ) {
        command.env(key, value);
    }
    Ok((command, display, title))
}

fn utf8_locale<'a>(lang: Option<&str>, lc_ctype: Option<&str>, lc_all: Option<&str>) -> Vec<(&'a str, &'a str)> {
    let mut values = Vec::new();
    if lc_all.is_some_and(|value| !is_utf8_locale(value)) {
        values.push(("LC_ALL", "en_US.UTF-8"));
    }
    if !lc_all.is_some_and(is_utf8_locale) {
        if !lang.is_some_and(is_utf8_locale) {
            values.push(("LANG", "en_US.UTF-8"));
        }
        if lc_ctype.is_some_and(|value| !is_utf8_locale(value)) {
            values.push(("LC_CTYPE", "en_US.UTF-8"));
        }
    }
    values
}

fn is_utf8_locale(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && !value.eq_ignore_ascii_case("C")
        && !value.eq_ignore_ascii_case("POSIX")
        && value.to_ascii_lowercase().contains("utf")
}

#[cfg(test)]
mod tests {
    use super::utf8_locale;

    #[test]
    fn missing_or_c_locale_becomes_utf8_without_replacing_korean_utf8() {
        assert_eq!(utf8_locale(None, None, None), vec![("LANG", "en_US.UTF-8")]);
        assert_eq!(utf8_locale(Some("C"), None, None), vec![("LANG", "en_US.UTF-8")]);
        assert!(utf8_locale(Some("ko_KR.UTF-8"), None, None).is_empty());
        assert_eq!(
            utf8_locale(Some("ko_KR.UTF-8"), Some("C"), Some("POSIX")),
            vec![("LC_ALL", "en_US.UTF-8"), ("LC_CTYPE", "en_US.UTF-8")]
        );
    }
}
