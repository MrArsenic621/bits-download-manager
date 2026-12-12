use aria2_ws::{Client, TaskOptions};
use rand::Rng;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    future::Future,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tauri::{AppHandle, Manager};

use crate::model::{Aria2Option, Aria2OptionKind, GlobalStat, Settings};

const RPC_KEYS: [&str; 13] = [
    "gid",
    "status",
    "totalLength",
    "completedLength",
    "downloadSpeed",
    "uploadSpeed",
    "errorCode",
    "errorMessage",
    "dir",
    "files",
    "bittorrent",
    "infoHash",
    "connections",
];

/// Options the daemon process owns; they cannot be overridden from settings.
const MANAGED_OPTIONS: &[&str] = &[
    "enable-rpc",
    "rpc-listen-all",
    "rpc-listen-port",
    "rpc-secret",
    "rpc-secure",
    "rpc-certificate",
    "rpc-private-key",
    "rpc-user",
    "rpc-passwd",
    "input-file",
    "save-session",
    "save-session-interval",
    "stop-with-process",
    "daemon",
    "dir",
    "split",
    "max-concurrent-downloads",
    "max-overall-download-limit",
    "all-proxy",
];

/// Options that cannot be re-applied to a running daemon.
const RESTART_OPTIONS: &[&str] = &[
    "enable-rpc",
    "daemon",
    "input-file",
    "save-session",
    "save-session-interval",
    "stop-with-process",
    "no-netrc",
    "no-conf",
    "conf-path",
    "deferred-input",
    "rpc-listen-all",
    "rpc-listen-port",
    "rpc-secret",
    "rpc-secure",
    "rpc-certificate",
    "rpc-private-key",
    "rpc-user",
    "rpc-passwd",
    "event-poll",
    "async-dns",
    "async-dns-server",
    "listen-port",
    "dht-listen-port",
    "enable-dht",
    "enable-dht6",
    "bt-enable-lpd",
    "dht-file-path",
    "dht-file-path6",
    "server-stat-if",
];

pub fn is_managed_option(name: &str) -> bool {
    MANAGED_OPTIONS.contains(&name)
}

fn is_restart_option(name: &str) -> bool {
    RESTART_OPTIONS.contains(&name)
}

/* ================= JSON-RPC client ================= */

/// Blocking facade over the async `aria2-ws` client.
///
/// Tauri commands run on blocking threads, so the runtime is owned here and
/// every call is driven with `Runtime::block_on`.
pub struct RpcClient {
    rt: tokio::runtime::Runtime,
    client: Client,
}

impl RpcClient {
    pub fn connect(port: u16, secret: &str) -> Result<Self, String> {
        Self::connect_retry(port, secret, 1)
    }

    /// Connect, retrying while a freshly spawned daemon brings its RPC
    /// endpoint up.
    pub fn connect_retry(port: u16, secret: &str, attempts: u32) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("aria2-rpc")
            .enable_all()
            .build()
            .map_err(|e| format!("failed to start aria2 RPC runtime: {e}"))?;
        let url = format!("ws://127.0.0.1:{port}/jsonrpc");

        let mut last_error = String::new();
        for attempt in 0..attempts.max(1) {
            match rt.block_on(Client::connect(&url, Some(secret))) {
                Ok(client) => return Ok(RpcClient { rt, client }),
                Err(e) => last_error = e.to_string(),
            }
            if attempt + 1 < attempts {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Err(format!("failed to connect to aria2 RPC: {last_error}"))
    }

    fn block<T>(
        &self,
        fut: impl Future<Output = std::result::Result<T, aria2_ws::Error>>,
    ) -> Result<T, String> {
        self.rt.block_on(fut).map_err(|e| e.to_string())
    }

    /* ---- download controls ---- */

    pub fn add_uri(&self, uris: &[String], options: Option<Value>) -> Result<String, String> {
        self.block(self.client.add_uri(
            uris.to_vec(),
            task_options(options),
            None,
            None,
        ))
    }

    /// Add a torrent from its base64-encoded contents.
    pub fn add_torrent(
        &self,
        torrent_base64: &str,
        options: Option<Value>,
    ) -> Result<String, String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(torrent_base64)
            .map_err(|e| format!("invalid torrent payload: {e}"))?;
        let extra = options
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        self.block(self.client.add_torrent(
            bytes,
            None,
            Some(TaskOptions {
                extra_options: extra,
                ..Default::default()
            }),
            None,
            None,
        ))
    }

    pub fn pause(&self, gid: &str) -> Result<(), String> {
        self.block(self.client.pause(gid))
    }

    pub fn unpause(&self, gid: &str) -> Result<(), String> {
        self.block(self.client.unpause(gid))
    }

    pub fn remove(&self, gid: &str) -> Result<(), String> {
        self.block(self.client.remove(gid))
    }

    pub fn remove_download_result(&self, gid: &str) -> Result<(), String> {
        self.block(self.client.remove_download_result(gid))
    }

    pub fn pause_all(&self) -> Result<(), String> {
        self.block(self.client.pause_all())
    }

    pub fn unpause_all(&self) -> Result<(), String> {
        self.block(self.client.unpause_all())
    }

    /// Change options for a specific download (e.g. speed limits).
    pub fn change_option(&self, gid: &str, options: Value) -> Result<(), String> {
        self.change_options(
            "changeOption",
            vec![
                Value::String(gid.to_string()),
                Value::Object(option_object(options)),
            ],
        )
    }

    /// Change global options at runtime (concurrency, overall speed limit).
    pub fn change_global_option(&self, options: Value) -> Result<(), String> {
        self.change_options(
            "changeGlobalOption",
            vec![Value::Object(option_object(options))],
        )
    }

    /// Push saved aria2 options to the running daemon, one at a time so a
    /// single invalid value is reported by name.
    pub fn apply_global_options(&self, options: &BTreeMap<String, String>) -> Result<(), String> {
        for (key, value) in options {
            if is_managed_option(key) {
                continue;
            }
            let mut extra = Map::new();
            extra.insert(key.clone(), Value::String(value.clone()));
            self.change_options("changeGlobalOption", vec![Value::Object(extra)])
                .map_err(|e| format!("failed to apply --{key}: {e}"))?;
        }
        Ok(())
    }

    /// aria2's `change*Option` methods reply with the string "OK"; the
    /// library's typed helpers try to decode that into `()` and fail, so call
    /// them through the generic transport instead.
    fn change_options(&self, method: &str, params: Vec<Value>) -> Result<(), String> {
        self.block(self.client.call_and_wait::<Value>(method, params))
            .map(|_| ())
    }

    /* ---- status queries ---- */

    pub fn get_version(&self) -> Result<String, String> {
        self.block(self.client.get_version()).map(|v| v.version)
    }

    pub fn tell_active(&self) -> Result<Vec<Value>, String> {
        let keys = Some(RPC_KEYS.iter().map(|k| k.to_string()).collect());
        self.block(self.client.custom_tell_active(keys))
            .map(maps_to_values)
    }

    pub fn tell_waiting(&self, offset: u64, num: u64) -> Result<Vec<Value>, String> {
        let keys = Some(RPC_KEYS.iter().map(|k| k.to_string()).collect());
        self.block(
            self.client
                .custom_tell_waiting(offset as i32, num as i32, keys),
        )
        .map(maps_to_values)
    }

    pub fn tell_stopped(&self, offset: u64, num: u64) -> Result<Vec<Value>, String> {
        let keys = Some(RPC_KEYS.iter().map(|k| k.to_string()).collect());
        self.block(
            self.client
                .custom_tell_stopped(offset as i32, num as i32, keys),
        )
        .map(maps_to_values)
    }

    pub fn get_global_stat(&self) -> Result<GlobalStat, String> {
        let stat = self.block(self.client.get_global_stat())?;
        Ok(GlobalStat {
            download_speed: stat.download_speed,
            upload_speed: stat.upload_speed,
            num_active: stat.num_active.max(0) as u64,
            num_waiting: stat.num_waiting.max(0) as u64,
            num_stopped: stat.num_stopped.max(0) as u64,
        })
    }

    /* ---- session lifecycle ---- */

    pub fn save_session(&self) -> Result<(), String> {
        self.block(self.client.save_session())
    }

    pub fn shutdown(&self) -> Result<(), String> {
        self.block(self.client.shutdown())
    }
}

fn to_task_options(options: Value) -> TaskOptions {
    match options {
        Value::Object(extra_options) => TaskOptions {
            extra_options,
            ..Default::default()
        },
        _ => TaskOptions::default(),
    }
}

fn option_object(options: Value) -> Map<String, Value> {
    match options {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn task_options(options: Option<Value>) -> Option<TaskOptions> {
    options.map(to_task_options)
}

fn maps_to_values(maps: Vec<Map<String, Value>>) -> Vec<Value> {
    maps.into_iter().map(Value::Object).collect()
}

/* ================= Process management ================= */

pub struct Aria2Process {
    child: Option<Child>,
    rpc_path: PathBuf,
}

impl Aria2Process {
    /// Start (or reuse) the aria2 daemon and return an RPC client bound to it.
    pub fn start(app: &AppHandle, settings: &Settings) -> Result<(Arc<RpcClient>, Self), String> {
        let app_data = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("failed to resolve app data dir: {e}"))?;

        let rpc_path = app_data.join("rpc.json");

        // Reuse an already-running daemon from a previous launch.
        if let Ok(cfg) = fs::read_to_string(&rpc_path) {
            if let Ok(json) = serde_json::from_str::<Value>(&cfg) {
                if let (Some(port), Some(secret)) = (
                    json.get("port").and_then(|v| v.as_u64()),
                    json.get("secret").and_then(|v| v.as_str()),
                ) {
                    if let Ok(client) = RpcClient::connect(port as u16, secret) {
                        if client.get_version().is_ok() {
                            return Ok((
                                Arc::new(client),
                                Aria2Process {
                                    child: None,
                                    rpc_path,
                                },
                            ));
                        }
                    }
                }
            }
        }

        // Fresh start.
        let binary = Self::ensure_binary(app)?;
        let port = Self::find_free_port();
        let secret: String = rand::thread_rng()
            .sample_iter(&rand::distributions::Alphanumeric)
            .take(32)
            .map(char::from)
            .collect();

        let downloads_dir = if !settings.default_dir.is_empty() {
            PathBuf::from(&settings.default_dir)
        } else {
            default_download_dir(&app_data)
        };
        fs::create_dir_all(&downloads_dir).map_err(|e| e.to_string())?;

        let session_path = app_data.join("session.txt");
        if !session_path.exists() {
            fs::File::create(&session_path).map_err(|e| e.to_string())?;
        }

        let args = build_args(settings, port, &secret, &session_path, &downloads_dir);

        let mut cmd = Command::new(&binary);
        cmd.args(args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("failed to start aria2: {e}"))?;

        // Wait for the RPC endpoint to come up (up to ~5s).
        let client = match RpcClient::connect_retry(port, &secret, 25) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "aria2 RPC endpoint did not come up: {e}. Check the aria2 options in Settings."
                ));
            }
        };

        let cfg = json_rpc_config(port, &secret);
        fs::write(&rpc_path, cfg).map_err(|e| e.to_string())?;

        Ok((
            client,
            Aria2Process {
                child: Some(child),
                rpc_path,
            },
        ))
    }

    /// Gracefully save the session and shut the daemon down.
    pub fn stop(self, client: &RpcClient) {
        let _ = client.save_session();
        let _ = client.shutdown();
        std::thread::sleep(Duration::from_millis(400));
        if let Some(mut child) = self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_file(&self.rpc_path);
    }

    fn find_free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    pub fn ensure_binary(app: &AppHandle) -> Result<PathBuf, String> {
        let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let bin_dir = app_data.join("bin");
        let target = bin_dir.join("aria2c.exe");

        if target.exists() {
            return Ok(target);
        }

        // Candidate source locations, in order.
        let mut candidates: Vec<PathBuf> = Vec::new();
        candidates.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("bin")
                .join("windows")
                .join("aria2c.exe"),
        ); // dev / source build
        if let Ok(res) = app.path().resource_dir() {
            candidates.push(res.join("bin").join("windows").join("aria2c.exe")); // bundled resource
            candidates.push(res.join("aria2c.exe"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                // Tauri external binaries get a target-triple suffix in release.
                candidates.push(dir.join("aria2c-x86_64-pc-windows-msvc.exe"));
                candidates.push(dir.join("aria2c.exe"));
            }
        }

        for candidate in candidates {
            if candidate.exists() {
                fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
                fs::copy(&candidate, &target).map_err(|e| e.to_string())?;
                return Ok(target);
            }
        }

        Err("aria2c binary not found — bundled binary is missing".into())
    }
}

/* ================= Daemon arguments ================= */

fn build_args(
    settings: &Settings,
    port: u16,
    secret: &str,
    session_path: &Path,
    downloads_dir: &Path,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--enable-rpc".into(),
        "--rpc-listen-all=false".into(),
        format!("--rpc-listen-port={port}"),
        format!("--rpc-secret={secret}"),
        format!("--input-file={}", session_path.display()),
        format!("--save-session={}", session_path.display()),
        "--save-session-interval=10".into(),
        "--continue=true".into(),
        "--auto-file-renaming=false".into(),
        "--allow-overwrite=false".into(),
        "--max-connection-per-server=16".into(),
        "--summary-interval=1".into(),
        "--console-log-level=warn".into(),
        format!("--stop-with-process={}", std::process::id()),
    ];

    // User options first; the settings-backed options below win on conflict.
    for (key, value) in &settings.aria2_options {
        if !is_managed_option(key) && !value.is_empty() {
            args.push(format!("--{key}={value}"));
        }
    }

    args.extend([
        format!("--dir={}", downloads_dir.display()),
        format!(
            "--max-concurrent-downloads={}",
            settings.max_concurrent_downloads
        ),
        format!("--split={}", settings.default_split),
        format!(
            "--max-overall-download-limit={}",
            settings.global_speed_limit
        ),
    ]);
    if !settings.global_proxy.is_empty() {
        args.push(format!("--all-proxy={}", settings.global_proxy));
    }
    args
}

fn json_rpc_config(port: u16, secret: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "port": port,
        "secret": secret,
    }))
    .unwrap_or_default()
}

/// Prefer the user's Downloads folder; fall back to the app data dir.
pub fn default_download_dir(app_data: &PathBuf) -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let downloads = PathBuf::from(profile).join("Downloads");
        if downloads.exists() {
            return downloads;
        }
    }
    app_data.join("downloads")
}

/* ================= Option catalog ================= */

/// Parse `aria2c --help=#all` into a catalog the settings UI can render.
pub fn option_catalog(binary: &Path) -> Result<Vec<Aria2Option>, String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--help=#all")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("failed to run aria2c --help: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "aria2c --help failed with status {}",
            output.status
        ));
    }
    Ok(parse_option_catalog(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_option_catalog(text: &str) -> Vec<Aria2Option> {
    let mut raw: Vec<(Option<char>, String, String, String)> = Vec::new();
    let mut current: Option<(Option<char>, String, String, String)> = None;

    for line in text.lines() {
        if let Some((short, name, arg, desc)) = parse_option_header(line) {
            if let Some(entry) = current.take() {
                raw.push(entry);
            }
            current = Some((short, name, arg, desc));
        } else if let Some((_, _, _, body)) = current.as_mut() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(trimmed);
            }
        }
    }
    if let Some(entry) = current {
        raw.push(entry);
    }

    raw.into_iter()
        .filter_map(|(short, name, arg, body)| {
            if matches!(name.as_str(), "help" | "version") {
                return None;
            }
            let (description, possible, default, tags) = split_option_body(&body);
            let kind = classify_option(&possible, &default, &arg);
            let mut tags = tags;
            if tags.is_empty() {
                tags.push(fallback_tag(&name).to_string());
            }
            let default = non_empty(clean_default(&name, &default));
            Some(Aria2Option {
                managed: is_managed_option(&name),
                restart: is_restart_option(&name),
                name,
                short,
                kind,
                possible: non_empty(possible),
                default,
                description,
                tags,
            })
        })
        .collect()
}

/// Option headers start at column 1; continuation lines are indented further.
fn parse_option_header(line: &str) -> Option<(Option<char>, String, String, String)> {
    if !line.starts_with(" -") {
        return None;
    }
    let mut rest = &line[1..];
    let short = if rest.starts_with("--") {
        None
    } else {
        let bytes = rest.as_bytes();
        if bytes.len() < 4 || bytes[0] != b'-' || bytes[2] != b',' {
            return None;
        }
        let short = bytes[1] as char;
        rest = rest[3..].trim_start();
        Some(short)
    };
    rest = rest.strip_prefix("--")?;

    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(rest.len());
    if name_end == 0 {
        return None;
    }
    let name = rest[..name_end].to_string();
    let tail = &rest[name_end..];
    let arg_end = tail
        .find(|c: char| c.is_whitespace())
        .unwrap_or(tail.len());
    let arg = tail[..arg_end].to_string();
    let desc = tail[arg_end..].trim().to_string();
    Some((short, name, arg, desc))
}

fn split_option_body(body: &str) -> (String, String, String, Vec<String>) {
    let (head, tags) = match body.rfind("Tags:") {
        Some(i) => (&body[..i], body[i + 5..].trim()),
        None => (body, ""),
    };
    let (head, default) = match head.rfind("Default:") {
        Some(i) => (&head[..i], head[i + 8..].trim()),
        None => (head, ""),
    };
    let (desc, possible) = match head.rfind("Possible Values:") {
        Some(i) => (&head[..i], head[i + 16..].trim()),
        None => (head, ""),
    };

    let tags = tags
        .split(',')
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| {
            matches!(
                t.as_str(),
                "basic"
                    | "advanced"
                    | "http"
                    | "https"
                    | "ftp"
                    | "metalink"
                    | "bittorrent"
                    | "cookie"
                    | "hook"
                    | "file"
                    | "rpc"
                    | "checksum"
                    | "experimental"
                    | "deprecated"
            )
        })
        .collect();

    (
        desc.trim().to_string(),
        possible.to_string(),
        default.to_string(),
        tags,
    )
}

fn classify_option(possible: &str, default: &str, arg: &str) -> Aria2OptionKind {
    let parts: Vec<&str> = possible
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();

    let boolean_arg = arg.contains("true") && arg.contains("false");
    if boolean_arg || (parts.len() == 2 && parts.contains(&"true") && parts.contains(&"false")) {
        return Aria2OptionKind::Boolean;
    }
    if is_numeric_range(possible)
        && (default.is_empty() || default.chars().all(|c| c.is_ascii_digit()))
    {
        return Aria2OptionKind::Number;
    }
    if parts.len() > 1
        && parts
            .iter()
            .all(|p| !p.starts_with('/') && !p.contains("path") && p.len() < 24)
    {
        return Aria2OptionKind::Select;
    }
    Aria2OptionKind::Text
}

fn is_numeric_range(value: &str) -> bool {
    let Some((min, max)) = value.split_once('-') else {
        return false;
    };
    let valid = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    valid(min) && (max == "*" || valid(max))
}

fn clean_default(name: &str, default: &str) -> String {
    // The help output bakes in the machine running aria2c; never ship those.
    match name {
        "dir" | "conf-path" | "dht-file-path" | "dht-file-path6" => String::new(),
        "netrc-path" => "$HOME/.netrc".to_string(),
        _ => default.to_string(),
    }
}

fn fallback_tag(name: &str) -> &'static str {
    match name {
        "netrc-path" => "http",
        "metalink-base-uri" => "metalink",
        _ => "advanced",
    }
}

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/* ================= Tests ================= */

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    struct TestServer {
        port: u16,
    }

    impl TestServer {
        fn start() -> TestServer {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if let Ok(mut s) = stream {
                        std::thread::spawn(move || handle(&mut s));
                    }
                }
            });
            TestServer { port }
        }
    }

    fn handle(s: &mut TcpStream) {
        let mut buf = [0u8; 8192];
        let n = match s.read(&mut buf) {
            Ok(n) if n > 0 => n,
            _ => return,
        };
        let request = String::from_utf8_lossy(&buf[..n]);
        let path = request.split_whitespace().nth(1).unwrap_or("/");

        if path.starts_with("/slow/") {
            let total: usize = path.trim_start_matches("/slow/").parse().unwrap_or(1024);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
            );
            if s.write_all(header.as_bytes()).is_err() {
                return;
            }
            let chunk = vec![0u8; 64 * 1024];
            let mut sent = 0usize;
            while sent < total {
                let take = chunk.len().min(total - sent);
                if s.write_all(&chunk[..take]).is_err() {
                    return;
                }
                sent += take;
                std::thread::sleep(Duration::from_millis(50));
            }
        } else if path == "/big.bin" {
            let data = vec![0xABu8; 1024 * 1024];
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                data.len()
            );
            if s.write_all(header.as_bytes()).is_err() {
                return;
            }
            let _ = s.write_all(&data);
        } else {
            let _ = s.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    }

    fn spawn_aria2() -> (RpcClient, Child) {
        let port = {
            TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port()
        };
        let secret = "test-secret";
        let dir = std::env::temp_dir().join(format!("aria2-rpc-test-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        let session = dir.join("session.txt");
        std::fs::write(&session, "").unwrap();

        let mut cmd = Command::new("bin/windows/aria2c.exe");
        cmd.args([
            "--enable-rpc",
            "--rpc-listen-all=false",
            &format!("--rpc-listen-port={port}"),
            &format!("--rpc-secret={secret}"),
            &format!("--dir={}", dir.display()),
            &format!("--input-file={}", session.display()),
            &format!("--save-session={}", session.display()),
            "--continue=true",
            "--console-log-level=warn",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let child = cmd.spawn().unwrap();
        let client = RpcClient::connect_retry(port, secret, 25).expect("aria2 RPC came up");
        (client, child)
    }

    #[test]
    fn rpc_lifecycle() {
        let server = TestServer::start();
        let (client, mut child) = spawn_aria2();

        let one = json!({ "split": "1", "max-connection-per-server": "1" });

        client
            .apply_global_options(&BTreeMap::from([(
                "max-download-result".to_string(),
                "42".to_string(),
            )]))
            .expect("global option should apply");

        // Slow download: pause then resume.
        let url = format!("http://127.0.0.1:{}/slow/2097152", server.port);
        let gid = client.add_uri(&[url], Some(one.clone())).unwrap();
        assert!(!gid.is_empty());

        std::thread::sleep(Duration::from_millis(400));
        client.pause(&gid).unwrap();
        let waiting = client.tell_waiting(0, 100).unwrap();
        let status = waiting
            .iter()
            .find(|w| w.get("gid").and_then(|g| g.as_str()) == Some(gid.as_str()))
            .and_then(|w| w.get("status").and_then(|s| s.as_str()))
            .unwrap_or("");
        assert_eq!(status, "paused", "expected paused status");

        client.unpause(&gid).unwrap();
        client.remove(&gid).unwrap();
        client.remove_download_result(&gid).unwrap();

        // Fast download: wait for completion.
        let url2 = format!("http://127.0.0.1:{}/big.bin", server.port);
        let gid2 = client.add_uri(&[url2], Some(one)).unwrap();

        let mut complete = false;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(200));
            let stopped = client.tell_stopped(0, 20).unwrap();
            if stopped.iter().any(|s| {
                s.get("gid").and_then(|g| g.as_str()) == Some(gid2.as_str())
                    && s.get("status").and_then(|x| x.as_str()) == Some("complete")
            }) {
                complete = true;
                break;
            }
        }
        assert!(complete, "download did not complete in time");

        let stat = client.get_global_stat().unwrap();
        assert!(
            stat.num_stopped > 0 || stat.num_active > 0,
            "expected downloads to be reported"
        );

        let _ = client.shutdown();
        std::thread::sleep(Duration::from_millis(300));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn parses_option_catalog_from_help() {
        let text = r#"Usage: aria2c [OPTIONS]
Options:
 -v, --version                Print the version number and exit.

                              Tags: #basic

 -t, --timeout=SEC            Set timeout in seconds.

                              Possible Values: 1-600
                              Default: 60
                              Tags: #http, #ftp

 --check-integrity[=true|false] Check file integrity.

                              Default: false
                              Tags: #bittorrent

 -d, --dir=DIR                The directory to store the downloaded file.

                              Default: C:\Users\someone
                              Tags: #basic, #file

 --file-allocation=METHOD     Specify file allocation method.

                              Possible Values: none, prealloc, trunc, falloc
                              Default: prealloc
                              Tags: #basic, #file
"#;
        let options = parse_option_catalog(text);
        assert_eq!(options.len(), 4);
        assert!(options.iter().all(|o| o.name != "help" && o.name != "version"));

        let timeout = options.iter().find(|o| o.name == "timeout").unwrap();
        assert_eq!(timeout.short, Some('t'));
        assert_eq!(timeout.kind, Aria2OptionKind::Number);
        assert_eq!(timeout.default.as_deref(), Some("60"));
        assert_eq!(
            timeout.tags,
            vec!["http".to_string(), "ftp".to_string()]
        );

        let integrity = options
            .iter()
            .find(|o| o.name == "check-integrity")
            .unwrap();
        assert_eq!(integrity.kind, Aria2OptionKind::Boolean);

        let dir = options.iter().find(|o| o.name == "dir").unwrap();
        assert_eq!(dir.default, None);
        assert!(dir.managed);

        let allocation = options
            .iter()
            .find(|o| o.name == "file-allocation")
            .unwrap();
        assert_eq!(allocation.kind, Aria2OptionKind::Select);
        assert_eq!(
            allocation.possible.as_deref(),
            Some("none, prealloc, trunc, falloc")
        );
    }

    #[test]
    fn managed_and_restart_flags_are_consistent() {
        assert!(is_managed_option("rpc-secret"));
        assert!(is_managed_option("dir"));
        assert!(!is_managed_option("timeout"));
        assert!(is_restart_option("no-netrc"));
        assert!(!is_restart_option("timeout"));
    }

    #[test]
    fn daemon_args_apply_user_options_but_not_managed_ones() {
        let mut settings = Settings::default();
        settings.default_split = 4;
        settings
            .aria2_options
            .insert("bt-max-peers".into(), "77".into());
        settings
            .aria2_options
            .insert("rpc-secret".into(), "evil".into());

        let args = build_args(
            &settings,
            6800,
            "real",
            Path::new("session.txt"),
            Path::new("downloads"),
        );
        assert!(args.contains(&"--bt-max-peers=77".to_string()));
        assert!(!args.iter().any(|a| a.contains("evil")));
        assert_eq!(
            args.iter()
                .filter(|a| a.starts_with("--rpc-secret="))
                .count(),
            1
        );
        assert!(args.contains(&"--split=4".to_string()));
        assert!(args.contains(&"--max-overall-download-limit=0".to_string()));
    }

    #[test]
    fn catalogs_the_bundled_binary() {
        let binary = Path::new("bin/windows/aria2c.exe");
        if !binary.exists() {
            return;
        }
        let options = option_catalog(binary).expect("aria2 help should parse");
        assert!(
            options.len() > 150,
            "expected the full aria2 option set, got {}",
            options.len()
        );
        for name in [
            "max-concurrent-downloads",
            "bt-max-peers",
            "all-proxy",
            "rpc-secret",
            "file-allocation",
        ] {
            assert!(
                options.iter().any(|o| o.name == name),
                "missing option --{name}"
            );
        }
        let split = options.iter().find(|o| o.name == "split").unwrap();
        assert!(split.managed);
        let seed_time = options
            .iter()
            .find(|o| o.name == "seed-time")
            .unwrap();
        assert_eq!(seed_time.kind, Aria2OptionKind::Text);
        let concurrency = options
            .iter()
            .find(|o| o.name == "max-concurrent-downloads")
            .unwrap();
        assert_eq!(concurrency.kind, Aria2OptionKind::Number);
        let integrity = options
            .iter()
            .find(|o| o.name == "check-integrity")
            .unwrap();
        assert_eq!(integrity.kind, Aria2OptionKind::Boolean);
    }
}
