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
            Self::Cursor => &["agent", "cursor-agent"],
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
        let mut candidates = kind.executables();
        let override_command = configurations.get(&kind);
        let configured_names;
        if let Some(configuration) = override_command {
            configured_names = [configuration.command.trim()];
            candidates = &configured_names;
        }
        let resolved = candidates
            .iter()
            .find(|command| resolve_executable(command, path_env, &cwd).is_some());
        AgentDetection {
            kind,
            command: resolved.unwrap_or(&candidates[0]).to_string(),
            installed: resolved.is_some(),
        }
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
    } else if let Some(configuration) = configuration {
        let command = configuration.command.trim();
        if command.len() > 4096
            || configuration.args.len() > 128
            || configuration.args.iter().map(String::len).sum::<usize>() > 32 * 1024
            || configuration
                .args
                .iter()
                .any(|argument| argument.contains('\0'))
        {
            return Err("실행 파일이나 인수의 형식이 올바르지 않습니다.".into());
        }
        let program = resolve_executable(command, path_env, cwd)
            .ok_or_else(|| format!("실행 파일을 찾을 수 없습니다. {command}"))?;
        (program, command.to_owned(), configuration.args)
    } else {
        let (program, display) = kind
            .executables()
            .iter()
            .find_map(|name| {
                resolve_executable(name, path_env, cwd).map(|program| (program, *name))
            })
            .ok_or_else(|| format!("{} 실행 파일을 찾을 수 없습니다.", kind.title()))?;
        (program, display.to_owned(), Vec::new())
    };

    let title = if kind == TerminalKind::Custom {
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
    Ok((command, display, title))
}
