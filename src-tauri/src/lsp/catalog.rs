//! The language servers the editor can run, how each is found or installed, and how it starts.

use crate::setup;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, path::BaseDirectory};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Debug)]
pub enum Source {
    /// Shipped with the app as resources.
    Bundled,
    /// Installed on request into the app's data folder at a pinned version, started with Node.js.
    Npm {
        package: &'static str,
        version: &'static str,
        bin: &'static str,
    },
    /// Found on `PATH`; installed by the user with the toolchain's own command.
    Path {
        program: &'static str,
        hint: &'static str,
    },
}

#[derive(Debug)]
pub struct Spec {
    pub id: &'static str,
    pub source: Source,
    pub args: &'static [&'static str],
}

const LANGSERVERS_EXTRACTED: (&str, &str) = ("vscode-langservers-extracted", "4.10.0");

pub const SERVERS: &[Spec] = &[
    Spec {
        id: "typescript",
        source: Source::Bundled,
        args: &["--stdio"],
    },
    Spec {
        id: "python",
        source: Source::Npm {
            package: "pyright",
            version: "1.1.414",
            bin: "langserver.index.js",
        },
        args: &["--stdio"],
    },
    Spec {
        id: "css",
        source: Source::Npm {
            package: LANGSERVERS_EXTRACTED.0,
            version: LANGSERVERS_EXTRACTED.1,
            bin: "bin/vscode-css-language-server",
        },
        args: &["--stdio"],
    },
    Spec {
        id: "html",
        source: Source::Npm {
            package: LANGSERVERS_EXTRACTED.0,
            version: LANGSERVERS_EXTRACTED.1,
            bin: "bin/vscode-html-language-server",
        },
        args: &["--stdio"],
    },
    Spec {
        id: "json",
        source: Source::Npm {
            package: LANGSERVERS_EXTRACTED.0,
            version: LANGSERVERS_EXTRACTED.1,
            bin: "bin/vscode-json-language-server",
        },
        args: &["--stdio"],
    },
    Spec {
        id: "yaml",
        source: Source::Npm {
            package: "yaml-language-server",
            version: "2.0.0",
            bin: "bin/yaml-language-server",
        },
        args: &["--stdio"],
    },
    Spec {
        id: "bash",
        source: Source::Npm {
            package: "bash-language-server",
            version: "5.8.1",
            bin: "out/cli.js",
        },
        args: &["start"],
    },
    Spec {
        id: "rust",
        source: Source::Path {
            program: "rust-analyzer",
            hint: "터미널에서 `rustup component add rust-analyzer`로 설치한 뒤 다시 확인하세요.",
        },
        args: &[],
    },
    Spec {
        id: "go",
        source: Source::Path {
            program: "gopls",
            hint: "터미널에서 `go install golang.org/x/tools/gopls@latest`로 설치한 뒤 다시 확인하세요.",
        },
        args: &[],
    },
];

pub fn find(id: &str) -> Result<&'static Spec, String> {
    SERVERS
        .iter()
        .find(|spec| spec.id == id)
        .ok_or_else(|| "지원하지 않는 언어 서버입니다.".into())
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub installed: bool,
    pub installable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How to start a server: the program, its arguments, its working folder and `initializationOptions`.
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub options: Value,
}

const NODE_REQUIRED: &str = "Node.js 22.22.2 이상을 설치한 뒤 다시 연결하세요.";
const NPM_REQUIRED: &str = "Node.js(npm)를 설치한 뒤 다시 확인하세요.";

fn npm_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("language-servers"))
}

fn npm_entry(root: &Path, package: &str, version: &str, bin: &str) -> Option<PathBuf> {
    package_entry(&root.join(package), package, version, bin)
}

/// The server script inside an npm prefix, when the pinned version is installed there.
fn package_entry(prefix: &Path, package: &str, version: &str, bin: &str) -> Option<PathBuf> {
    let package_dir = prefix.join("node_modules").join(package);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(package_dir.join("package.json")).ok()?).ok()?;
    let entry = package_dir.join(bin);
    (manifest["version"] == version && entry.is_file()).then_some(entry)
}

pub fn info(spec: &Spec, data: &Path, path: &OsStr) -> ServerInfo {
    match spec.source {
        Source::Bundled => ServerInfo {
            installed: true,
            installable: false,
            note: None,
        },
        Source::Npm {
            package,
            version,
            bin,
        } => {
            let installed = npm_entry(data, package, version, bin).is_some();
            let npm = which::which_in("npm", Some(path), std::env::temp_dir()).is_ok();
            ServerInfo {
                installed,
                installable: !installed && npm,
                note: (!installed && !npm).then(|| NPM_REQUIRED.into()),
            }
        }
        Source::Path { program, hint } => {
            let installed = which::which_in(program, Some(path), std::env::temp_dir()).is_ok();
            ServerInfo {
                installed,
                installable: false,
                note: (!installed).then(|| hint.into()),
            }
        }
    }
}

pub fn server_info(app: &AppHandle, id: &str, path: &OsStr) -> Result<ServerInfo, String> {
    Ok(info(find(id)?, &npm_root(app)?, path))
}

fn bundled_typescript(app: &AppHandle) -> Result<(PathBuf, PathBuf), String> {
    #[cfg(debug_assertions)]
    {
        let dependencies = Path::new(env!("CARGO_MANIFEST_DIR")).join("../node_modules");
        let cli = dependencies.join("typescript-language-server/lib/cli.mjs");
        let tsserver = dependencies.join("flowdeck-typescript/lib/tsserver.js");
        if cli.is_file() && tsserver.is_file() {
            return Ok((cli, tsserver));
        }
    }
    let resources = app
        .path()
        .resolve("language-servers/typescript", BaseDirectory::Resource)
        .map_err(|e| e.to_string())?;
    let cli = resources.join("server/cli.mjs");
    let tsserver = resources.join("typescript/lib/tsserver.js");
    if cli.is_file() && tsserver.is_file() {
        Ok((cli, tsserver))
    } else {
        Err("앱의 TypeScript 언어 서버 파일을 찾을 수 없습니다.".into())
    }
}

pub fn typescript_options(tsserver: &Path) -> Value {
    json!({
        "disableAutomaticTypingAcquisition": true,
        "tsserver": { "path": tsserver, "useSyntaxServer": "never" }
    })
}

fn node_launch(
    entry: PathBuf,
    args: &[&str],
    path: &OsStr,
    options: Value,
) -> Result<Launch, String> {
    let node =
        which::which_in("node", Some(path), std::env::temp_dir()).map_err(|_| NODE_REQUIRED)?;
    let cwd = entry.parent().ok_or(NODE_REQUIRED)?.to_path_buf();
    let mut arguments = vec![entry.into_os_string()];
    arguments.extend(args.iter().map(OsString::from));
    Ok(Launch {
        program: node,
        args: arguments,
        cwd,
        options,
    })
}

pub fn launch(app: &AppHandle, id: &str, root: &Path, path: &OsStr) -> Result<Launch, String> {
    let spec = find(id)?;
    match spec.source {
        Source::Bundled => {
            let (cli, tsserver) = bundled_typescript(app)?;
            node_launch(cli, spec.args, path, typescript_options(&tsserver))
        }
        Source::Npm {
            package,
            version,
            bin,
        } => {
            let entry = npm_entry(&npm_root(app)?, package, version, bin)
                .ok_or("언어 서버가 설치되어 있지 않습니다. 먼저 설치하세요.")?;
            node_launch(entry, spec.args, path, json!({}))
        }
        Source::Path { program, hint } => {
            let program =
                which::which_in(program, Some(path), root).map_err(|_| hint.to_owned())?;
            Ok(Launch {
                program,
                args: spec.args.iter().map(OsString::from).collect(),
                cwd: root.to_path_buf(),
                options: json!({}),
            })
        }
    }
}

/// Packages being installed, so a second request for the same one waits for none and fails fast.
#[derive(Default)]
pub struct Installs(Mutex<HashSet<&'static str>>);

struct InstallGuard<'a>(&'a Installs, &'static str);

impl Drop for InstallGuard<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().remove(self.1);
    }
}

/// Installs an npm server at its pinned version into a fresh folder, then swaps it in whole,
/// so a failed or cancelled install never leaves a half-written server behind.
pub async fn install_npm(
    installs: &Installs,
    data: &Path,
    id: &str,
    path: &OsStr,
    report: impl FnMut(String) + Send,
) -> Result<(), String> {
    let spec = find(id)?;
    let Source::Npm {
        package,
        version,
        bin,
    } = spec.source
    else {
        return Err("앱에서 설치할 수 없는 언어 서버입니다.".into());
    };
    if npm_entry(data, package, version, bin).is_some() {
        return Ok(());
    }
    let npm = which::which_in("npm", Some(path), std::env::temp_dir()).map_err(|_| NPM_REQUIRED)?;
    if !installs.0.lock().unwrap().insert(package) {
        return Err("이미 설치 중입니다.".into());
    }
    let _guard = InstallGuard(installs, package);
    let staging = data.join(format!(".{package}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    let target = data.join(package);
    let spec_arg = format!("{package}@{version}");
    let staging_arg = staging.to_string_lossy().into_owned();
    // The sender lives until the install ends; nothing cancels it besides the run timeout.
    let (_keep, cancelled) = oneshot::channel();
    let result = setup::run_command(
        npm.as_os_str(),
        &[
            "install",
            "--prefix",
            &staging_arg,
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--save-exact",
            &spec_arg,
        ],
        path,
        &staging,
        cancelled,
        report,
    )
    .await;
    let finish = match result {
        Ok(true) if package_entry(&staging, package, version, bin).is_some() => {
            let _ = std::fs::remove_dir_all(&target);
            std::fs::rename(&staging, &target).map_err(|error| error.to_string())
        }
        Ok(true) => Err("설치한 언어 서버 파일을 찾을 수 없습니다.".into()),
        Ok(false) => Err("npm 설치가 실패했습니다. 출력 내용을 확인하세요.".into()),
        Err(error) => Err(error),
    };
    if finish.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    finish
}

pub async fn install(
    app: &AppHandle,
    installs: &Installs,
    id: &str,
    path: &OsStr,
    report: impl FnMut(String) + Send,
) -> Result<(), String> {
    install_npm(installs, &npm_root(app)?, id, path, report).await
}
