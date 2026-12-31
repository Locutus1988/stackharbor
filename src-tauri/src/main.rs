#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use bollard::models::ContainerSummaryStateEnum;
use bollard::query_parameters::{
    CreateImageOptionsBuilder, ListContainersOptionsBuilder, ListImagesOptionsBuilder,
    LogsOptionsBuilder, PruneImagesOptionsBuilder, RemoveContainerOptionsBuilder,
    RemoveImageOptionsBuilder, StatsOptionsBuilder, StopContainerOptionsBuilder,
};
use bollard::Docker;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

// ---------------------------------------------------------------------------
// Einstellungen
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    host: String,
    tls: bool,
    ca_cert: Option<String>,
    client_cert: Option<String>,
    client_key: Option<String>,
    refresh_secs: u64,
    tray_title: bool,
    show_stopped: bool,
    use_ssh: bool,
    ssh_host: String,
    ssh_port: u16,
    ssh_socket: String,
    ssh_key: Option<String>,
    stop_timeout: u64,
    #[serde(default)]
    dock_mode: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            host: "unix:///var/run/docker.sock".into(),
            tls: false,
            ca_cert: None,
            client_cert: None,
            client_key: None,
            refresh_secs: 10,
            tray_title: true,
            show_stopped: true,
            use_ssh: false,
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_socket: "/var/run/docker.sock".into(),
            ssh_key: None,
            stop_timeout: 10,
            dock_mode: "window".to_string(),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Stackharbor").join("settings.json"))
}

fn legacy_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DockerMenuBar").join("settings.json"))
}

fn load_settings() -> Settings {
    let raw = config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .or_else(|| legacy_config_path().and_then(|p| std::fs::read_to_string(p).ok()));
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn store_settings(s: &Settings) -> Result<(), String> {
    let path = config_path().ok_or("Kein Konfigurationsverzeichnis gefunden")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

fn fingerprint(s: &Settings) -> String {
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        s.host,
        s.tls,
        s.ca_cert,
        s.client_cert,
        s.client_key,
        s.use_ssh,
        s.ssh_host,
        s.ssh_port,
        s.ssh_socket,
        s.ssh_key,
        s.stop_timeout,
        s.dock_mode
    )
}

// ---------------------------------------------------------------------------
// Protokoll
// ---------------------------------------------------------------------------

fn log_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Library/Logs/Stackharbor")
}

fn log_file() -> PathBuf {
    log_dir().join("app.log")
}

fn rotate_log_if_needed() {
    if let Ok(meta) = std::fs::metadata(log_file()) {
        if meta.len() > 2 * 1024 * 1024 {
            let _ = std::fs::rename(log_file(), log_dir().join("app.log.1"));
        }
    }
}

fn log_event(level: &str, message: impl AsRef<str>) {
    let mut line = format!(
        "[{}] {:<5} {}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        level,
        message.as_ref()
    );
    line.push(char::from(10));
    eprint!("{}", line);
    rotate_log_if_needed();
    if std::fs::create_dir_all(log_dir()).is_err() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file())
    {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
}

fn log_err(context: &str, error: impl std::fmt::Display) -> String {
    let message = friendly(error.to_string());
    log_event("ERROR", format!("{}: {}", context, message));
    message
}

static CLIENT: OnceLock<Mutex<Option<(String, Docker)>>> = OnceLock::new();

// ---------------------------------------------------------------------------
// SSH-Tunnel zum entfernten Docker-Socket
// ---------------------------------------------------------------------------
// Ein entfernter Docker-Daemon, der nur über den Unix-Socket erreichbar ist,
// wird per SSH-Socket-Forwarding an einen lokalen Socket gebunden:
//   ssh -N -L /tmp/docker-menubar-xxxx.sock:/var/run/docker.sock user@host
// ---------------------------------------------------------------------------

struct Tunnel {
    child: Child,
    socket: PathBuf,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

static TUNNEL: OnceLock<Mutex<Option<Tunnel>>> = OnceLock::new();
static TUNNEL_INIT: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static TRAY_SIGNATURE: OnceLock<Mutex<String>> = OnceLock::new();
static PENDING_SETTINGS: AtomicBool = AtomicBool::new(false);

fn tunnel_registry() -> &'static Mutex<Option<Tunnel>> {
    TUNNEL.get_or_init(|| Mutex::new(None))
}

fn tunnel_socket_path(host: &str) -> PathBuf {
    let hash = host
        .bytes()
        .fold(5381u64, |h, b| h.wrapping_mul(33).wrapping_add(b as u64));
    PathBuf::from(format!("/tmp/dm-{:x}.sock", hash))
}

fn stop_tunnel() {
    if let Ok(mut guard) = tunnel_registry().lock() {
        if guard.take().is_some() {
            // Tunnel::drop beendet ssh und räumt den Socket auf
        }
    }
}

fn kill_stale_tunnels() {
    let output = Command::new("/bin/ps")
        .args(["-axo", "pid=,command="])
        .output();
    let Ok(output) = output else { return };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let mut parts = line.trim().splitn(2, ' ');
        let pid = parts.next().unwrap_or("");
        let cmd = parts.next().unwrap_or("");
        let ours = cmd.starts_with("/usr/bin/ssh")
            && cmd.contains("StreamLocalBindUnlink=yes")
            && cmd.contains("/tmp/dm-");
        if ours {
            if let Ok(pid) = pid.trim().parse::<u32>() {
                let _ = Command::new("/bin/kill")
                    .arg("-TERM")
                    .arg(pid.to_string())
                    .status();
                log_event(
                    "INFO",
                    format!("Verwaisten SSH-Tunnel beendet (PID {})", pid),
                );
            }
        }
    }
}

fn socket_ready(path: &Path) -> bool {
    use std::os::unix::net::UnixStream;
    UnixStream::connect(path).is_ok()
}

fn read_ssh_log() -> String {
    std::fs::read_to_string("/tmp/docker-menubar-ssh.log")
        .unwrap_or_default()
        .lines()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" ")
}

fn expand_tilde(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().to_string();
        }
    }
    trimmed.to_string()
}

async fn ensure_tunnel(settings: &Settings) -> Result<PathBuf, String> {
    let host = settings.ssh_host.trim();
    if host.is_empty() {
        return Err("SSH-Host fehlt (z. B. benutzer@server.local)".into());
    }
    let remote = if settings.ssh_socket.trim().is_empty() {
        "/var/run/docker.sock"
    } else {
        settings.ssh_socket.trim()
    };
    let socket = tunnel_socket_path(host);

    // Nur ein Tunnelaufbau gleichzeitig, sonst starten parallele Abfragen
    // mehrere ssh-Prozesse auf denselben Socket.
    let _init = TUNNEL_INIT
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;

    {
        let mut guard = tunnel_registry()
            .lock()
            .map_err(|_| "Tunnel-Sperre fehlgeschlagen".to_string())?;
        if let Some(tunnel) = guard.as_ref() {
            if socket_ready(&tunnel.socket) {
                return Ok(tunnel.socket.clone());
            }
        }
        // alten, nicht mehr funktionierenden Tunnel verwerfen
        *guard = None;
    }
    let _ = std::fs::remove_file(&socket);

    kill_stale_tunnels();
    let log = std::fs::File::create("/tmp/docker-menubar-ssh.log")
        .map_err(|e| format!("Logdatei: {}", e))?;
    let ssh_bin = std::env::var("DOCKER_MENUBAR_SSH_BIN").unwrap_or_else(|_| "/usr/bin/ssh".into());
    let mut cmd = Command::new(ssh_bin);
    cmd.arg("-N")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ConnectTimeout=8")
        .arg("-o")
        .arg("ServerAliveInterval=15")
        .arg("-o")
        .arg("ServerAliveCountMax=3")
        .arg("-o")
        .arg("StreamLocalBindUnlink=yes")
        .arg("-p")
        .arg(settings.ssh_port.max(1).to_string())
        .arg("-L")
        .arg(format!("{}:{}", socket.display(), remote));

    if let Some(key) = settings
        .ssh_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        let key_path = expand_tilde(key);
        if !Path::new(&key_path).exists() {
            return Err(format!(
                "SSH-Schlüssel nicht gefunden: {}. Bitte den Pfad in den Einstellungen prüfen.",
                key_path
            ));
        }
        cmd.arg("-i")
            .arg(&key_path)
            .arg("-o")
            .arg("IdentitiesOnly=yes");
    }

    cmd.arg(host)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));

    let child = cmd
        .spawn()
        .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;

    {
        let mut guard = tunnel_registry()
            .lock()
            .map_err(|_| "Tunnel-Sperre fehlgeschlagen".to_string())?;
        *guard = Some(Tunnel {
            child,
            socket: socket.clone(),
        });
    }

    for _ in 0..60 {
        if socket_ready(&socket) {
            log_event(
                "INFO",
                format!(
                    "SSH-Tunnel aktiv: {} -> {} ({})",
                    socket.display(),
                    remote,
                    host
                ),
            );
            return Ok(socket);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let detail = read_ssh_log();
    stop_tunnel();
    log_event(
        "ERROR",
        format!("SSH-Tunnel zu {} fehlgeschlagen: {}", host, detail),
    );
    Err(format!(
        "SSH-Tunnel zu {} konnte nicht aufgebaut werden. {}",
        host,
        if detail.contains("Permission denied") || detail.contains("publickey") {
            "SSH lehnt den Schlüssel ab. Prüfe den Schlüsselpfad oder ob der Schlüssel im ssh-agent liegt (ssh-add).".to_string()
        } else if detail.is_empty() {
            "Prüfe SSH-Schlüssel, Benutzername und Host.".to_string()
        } else {
            detail
        }
    ))
}

async fn client() -> Result<Docker, String> {
    let settings = load_settings();
    let key = fingerprint(&settings);
    let cache = CLIENT.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((k, docker)) = guard.as_ref() {
            if *k == key {
                return Ok(docker.clone());
            }
        }
    }
    let docker = build_client(&settings).await?;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((key, docker.clone()));
    }
    Ok(docker)
}

fn normalize_host(host: &str) -> String {
    let host = host.trim();
    if host.is_empty() {
        return "unix:///var/run/docker.sock".to_string();
    }
    if host.contains("://") {
        host.to_string()
    } else if host.starts_with('/') {
        format!("unix://{}", host)
    } else if host.ends_with(".sock") {
        format!("unix://{}", host)
    } else {
        format!("tcp://{}", host)
    }
}

async fn build_client(settings: &Settings) -> Result<Docker, String> {
    if settings.use_ssh {
        let socket = ensure_tunnel(settings).await?;
        return Docker::connect_with_unix(
            socket.to_string_lossy().as_ref(),
            10,
            bollard::API_DEFAULT_VERSION,
        )
        .map_err(|e| format!("Verbindung fehlgeschlagen: {}", e));
    }
    let raw = normalize_host(&settings.host);
    if settings.tls {
        let ca = settings
            .ca_cert
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .ok_or("TLS aktiv, aber kein CA-Zertifikat angegeben")?;
        let cert = settings
            .client_cert
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .ok_or("TLS aktiv, aber kein Client-Zertifikat angegeben")?;
        let key = settings
            .client_key
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .ok_or("TLS aktiv, aber kein Client-Schlüssel angegeben")?;
        let addr = raw
            .replacen("tcp://", "https://", 1)
            .replacen("http://", "https://", 1);
        return Docker::connect_with_ssl(
            &addr,
            Path::new(key),
            Path::new(cert),
            Path::new(ca),
            15,
            bollard::API_DEFAULT_VERSION,
        )
        .map_err(|e| format!("Verbindung fehlgeschlagen: {}", e));
    }
    if raw.starts_with("unix://") {
        let path = raw.trim_start_matches("unix://");
        return Docker::connect_with_unix(path, 10, bollard::API_DEFAULT_VERSION)
            .map_err(|e| format!("Verbindung fehlgeschlagen: {}", e));
    }
    Docker::connect_with_http(&raw, 15, bollard::API_DEFAULT_VERSION)
        .map_err(|e| format!("Verbindung fehlgeschlagen: {}", e))
}

// ---------------------------------------------------------------------------
// Datenmodelle für das Frontend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
struct PortDto {
    public: Option<u16>,
    private: u16,
    typ: String,
}

#[derive(Debug, Clone, Serialize)]
struct ContainerDto {
    id: String,
    name: String,
    image: String,
    state: String,
    status: String,
    created: i64,
    ports: Vec<PortDto>,
    health: Option<String>,
    compose_project: Option<String>,
    compose_files: Vec<String>,
    compose_dir: Option<String>,
    networks: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ImageDto {
    id: String,
    tags: Vec<String>,
    size: i64,
    created: i64,
    containers: i64,
}

#[derive(Debug, Clone, Serialize)]
struct NetworkDto {
    id: String,
    name: String,
    driver: String,
    scope: String,
    internal: bool,
    containers: usize,
}

#[derive(Debug, Clone, Serialize)]
struct DockerStatus {
    version: String,
    api_version: String,
    os: String,
    running: i64,
    paused: i64,
    stopped: i64,
    images: i64,
    cpu: i64,
    mem_total: i64,
    host: String,
}

#[derive(Debug, Clone, Serialize)]
struct StatsDto {
    cpu_percent: f64,
    mem_usage: u64,
    mem_limit: u64,
    mem_percent: f64,
    net_rx: u64,
    net_tx: u64,
    pids: u64,
}

fn simplify_state(value: Option<&ContainerSummaryStateEnum>) -> String {
    match value {
        Some(ContainerSummaryStateEnum::RUNNING) => "running",
        Some(ContainerSummaryStateEnum::EXITED) => "exited",
        Some(ContainerSummaryStateEnum::PAUSED) => "paused",
        Some(ContainerSummaryStateEnum::CREATED) => "created",
        Some(ContainerSummaryStateEnum::RESTARTING) => "restarting",
        Some(ContainerSummaryStateEnum::REMOVING) => "removing",
        Some(ContainerSummaryStateEnum::DEAD) => "dead",
        _ => "unknown",
    }
    .to_string()
}

fn to_dto(c: bollard::models::ContainerSummary) -> ContainerDto {
    // Docker listet dieselbe Bindung je Adresse (IPv4 und IPv6) mehrfach.
    // Fuer die Anzeige zaehlt die Bindung nur einmal.
    let mut seen: std::collections::HashSet<(Option<u16>, u16, String)> =
        std::collections::HashSet::new();
    let ports = c
        .ports
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let typ = p
                .typ
                .map(|t| format!("{:?}", t).to_lowercase())
                .unwrap_or_else(|| "tcp".into());
            if seen.insert((p.public_port, p.private_port, typ.clone())) {
                Some(PortDto {
                    public: p.public_port,
                    private: p.private_port,
                    typ,
                })
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let labels = c.labels.unwrap_or_default();
    let network_names: Vec<String> = c
        .network_settings
        .and_then(|settings| settings.networks)
        .map(|nets| nets.keys().cloned().collect())
        .unwrap_or_default();
    let name = c
        .names
        .unwrap_or_default()
        .first()
        .cloned()
        .unwrap_or_else(|| c.id.clone().unwrap_or_default().chars().take(12).collect())
        .trim_start_matches('/')
        .to_string();
    ContainerDto {
        id: c.id.unwrap_or_default(),
        name,
        image: c.image.unwrap_or_default(),
        state: simplify_state(c.state.as_ref()),
        status: c.status.unwrap_or_default(),
        created: c.created.unwrap_or(0),
        ports,
        health: c
            .health
            .and_then(|h| h.status)
            .map(|v| format!("{:?}", v).to_lowercase()),
        compose_project: labels.get("com.docker.compose.project").cloned(),
        compose_files: labels
            .get("com.docker.compose.project.config_files")
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(|path| path.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        compose_dir: labels
            .get("com.docker.compose.project.working_dir")
            .cloned(),
        networks: network_names,
    }
}

// ---------------------------------------------------------------------------
// Tauri Commands
// ---------------------------------------------------------------------------

#[tauri::command]
async fn log_location() -> String {
    log_file().to_string_lossy().to_string()
}

#[tauri::command]
async fn read_log(tail: Option<usize>) -> Result<String, String> {
    let content = std::fs::read_to_string(log_file()).unwrap_or_default();
    if content.is_empty() {
        return Ok("Noch keine Einträge vorhanden.".to_string());
    }
    let limit = tail.unwrap_or(400);
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(limit);
    let separator = char::from(10).to_string();
    Ok(lines[start..].join(&separator))
}

#[tauri::command]
async fn clear_log() -> Result<(), String> {
    std::fs::create_dir_all(log_dir()).map_err(|e| e.to_string())?;
    std::fs::write(log_file(), b"").map_err(|e| e.to_string())?;
    log_event("INFO", "Protokoll geleert");
    Ok(())
}

#[tauri::command]
async fn open_log_folder() -> Result<String, String> {
    let dir = log_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("open")
        .arg(&dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

fn shell_quote(value: &str) -> String {
    let quote = char::from(39);
    let backslash = char::from(92);
    let mut out = String::new();
    out.push(quote);
    for c in value.chars() {
        if c == quote {
            out.push(quote);
            out.push(backslash);
            out.push(quote);
            out.push(quote);
        } else {
            out.push(c);
        }
    }
    out.push(quote);
    out
}

fn ssh_settings_command(settings: &Settings, remote_command: &str) -> Result<Command, String> {
    let host = settings.ssh_host.trim();
    if host.is_empty() {
        return Err("SSH-Ziel fehlt".into());
    }
    let ssh_bin = std::env::var("DOCKER_MENUBAR_SSH_BIN").unwrap_or_else(|_| "/usr/bin/ssh".into());
    let mut cmd = Command::new(ssh_bin);
    cmd.arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ConnectTimeout=8")
        .arg("-p")
        .arg(settings.ssh_port.max(1).to_string());
    if let Some(key) = settings
        .ssh_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        cmd.arg("-i")
            .arg(expand_tilde(key))
            .arg("-o")
            .arg("IdentitiesOnly=yes");
    }
    cmd.arg(host).arg(remote_command);
    Ok(cmd)
}

async fn map_container_path(docker: &Docker, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(list) = docker
        .list_containers(Some(
            ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
    else {
        return out;
    };
    for container in list {
        for mount in container.mounts.unwrap_or_default() {
            let (Some(source), Some(destination)) = (mount.source, mount.destination) else {
                continue;
            };
            if destination == "/" || !path.starts_with(&destination) {
                continue;
            }
            let rest = &path[destination.len()..];
            let candidate = format!("{}{}", source.trim_end_matches('/'), rest);
            if !out.iter().any(|known| known == &candidate) {
                out.push(candidate);
            }
        }
    }
    out
}

async fn compose_paths(docker: &Docker) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(list) = docker
        .list_containers(Some(
            ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
    {
        for container in list {
            if let Some(labels) = container.labels {
                if let Some(value) = labels.get("com.docker.compose.project.config_files") {
                    for path in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                        if !out.iter().any(|known| known == path) {
                            out.push(path.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
struct ProjectContainer {
    id: String,
    name: String,
    state: String,
}

#[derive(Debug, Clone, Serialize)]
struct ComposeProject {
    name: String,
    working_dir: Option<String>,
    files: Vec<String>,
    containers: Vec<ProjectContainer>,
}

async fn compose_base_dir(settings: &Settings) -> String {
    if settings.use_ssh {
        match ssh_settings_command(settings, r#"printf '%s/docker' "$HOME""#) {
            Ok(mut cmd) => match cmd.output() {
                Ok(output) if output.status.success() => {
                    String::from_utf8_lossy(&output.stdout).trim().to_string()
                }
                _ => String::new(),
            },
            Err(_) => String::new(),
        }
    } else {
        dirs::home_dir()
            .map(|home| format!("{}/docker", home.to_string_lossy()))
            .unwrap_or_default()
    }
}

async fn discover_stack_files(settings: &Settings, base: &str) -> Vec<String> {
    if base.is_empty() {
        return Vec::new();
    }
    let script = format!(
        r#"for f in {}/*/docker-compose.yml; do [ -f "$f" ] && echo "$f"; done"#,
        shell_quote(base)
    );
    let output = if settings.use_ssh {
        match ssh_settings_command(settings, &script) {
            Ok(mut cmd) => cmd.output(),
            Err(_) => return Vec::new(),
        }
    } else {
        Command::new("/bin/sh").arg("-c").arg(&script).output()
    };
    match output {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| line.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

async fn env_files_in_dir(settings: &Settings, dir: &str) -> Vec<String> {
    if dir.is_empty() {
        return Vec::new();
    }
    let script = format!(
        "ls -1 {}/.env {}/*.env 2>/dev/null",
        shell_quote(dir),
        shell_quote(dir)
    );
    let output = if settings.use_ssh {
        match ssh_settings_command(settings, &script) {
            Ok(mut cmd) => cmd.output(),
            Err(_) => return Vec::new(),
        }
    } else {
        Command::new("/bin/sh").arg("-c").arg(&script).output()
    };

    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| line.to_string())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[tauri::command]
async fn list_compose_projects() -> Result<Vec<ComposeProject>, String> {
    let docker = client().await?;
    let list = docker
        .list_containers(Some(
            ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
        .map_err(|e| log_err("list_compose_projects", e))?;

    let mut projects: Vec<ComposeProject> = Vec::new();
    for container in list {
        let labels = match container.labels {
            Some(labels) => labels,
            None => continue,
        };
        let name = match labels.get("com.docker.compose.project") {
            Some(name) if !name.is_empty() => name.clone(),
            _ => continue,
        };
        let files: Vec<String> = labels
            .get("com.docker.compose.project.config_files")
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(|path| path.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let working_dir = labels
            .get("com.docker.compose.project.working_dir")
            .cloned();

        let entry = ProjectContainer {
            id: container.id.clone().unwrap_or_default(),
            name: container
                .names
                .unwrap_or_default()
                .first()
                .cloned()
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_string(),
            state: simplify_state(container.state.as_ref()),
        };

        if let Some(project) = projects.iter_mut().find(|p| p.name == name) {
            for file in files {
                if !project.files.iter().any(|known| known == &file) {
                    project.files.push(file);
                }
            }
            project.containers.push(entry);
        } else {
            projects.push(ComposeProject {
                name,
                working_dir,
                files,
                containers: vec![entry],
            });
        }
    }

    // Zusätzlich Stacks aus dem Arbeitsverzeichnis aufnehmen, auch ohne Container.
    let settings = load_settings();
    let base = compose_base_dir(&settings).await;
    for file in discover_stack_files(&settings, &base).await {
        if projects
            .iter()
            .any(|p| p.files.iter().any(|known| known == &file))
        {
            continue;
        }
        let parent = Path::new(&file)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = Path::new(&parent)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "stack".to_string());
        projects.push(ComposeProject {
            name,
            working_dir: Some(parent),
            files: vec![file],
            containers: Vec::new(),
        });
    }

    // Pfade vereinheitlichen: Portainer-Labels nennen teils Container-Pfade,
    // teils Host-Pfade für dieselbe Datei.
    for project in projects.iter_mut() {
        let mut normalized: Vec<String> = Vec::new();
        for file in project.files.drain(..) {
            let resolved = resolve_existing_path(&settings, &docker, &file)
                .await
                .unwrap_or(file);
            if !normalized.contains(&resolved) {
                normalized.push(resolved);
            }
        }
        project.files = normalized;
    }

    // .env-Dateien im Projektordner ergänzen, damit sie mitbearbeitet werden können.
    for project in projects.iter_mut() {
        let mut dirs: Vec<String> = Vec::new();
        for file in project.files.iter() {
            if let Some(parent) = Path::new(file).parent() {
                let dir = parent.to_string_lossy().to_string();
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
        for dir in dirs {
            for env in env_files_in_dir(&settings, &dir).await {
                if !project.files.iter().any(|known| known == &env) {
                    project.files.push(env);
                }
            }
        }
    }

    projects.sort_by(|a, b| a.name.cmp(&b.name));
    log_event(
        "INFO",
        format!("Compose-Projekte geladen: {}", projects.len()),
    );
    Ok(projects)
}

#[derive(Debug, Clone, Serialize)]
struct ComposeFile {
    path: String,
    content: String,
}

#[tauri::command]
async fn default_compose_dir() -> Result<String, String> {
    let settings = load_settings();
    Ok(compose_base_dir(&settings).await)
}

#[tauri::command]
async fn create_compose_file(dir: String, name: String, content: String) -> Result<String, String> {
    let project = name.trim().to_string();
    if project.is_empty()
        || !project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err(
            "Projektname darf nur Buchstaben, Zahlen, Punkt, Binde- und Unterstrich enthalten."
                .to_string(),
        );
    }
    let base = dir.trim().trim_end_matches('/').to_string();
    if !base.starts_with('/') || base.contains("..") {
        return Err("Zielordner muss ein absoluter Pfad ohne .. sein.".to_string());
    }
    if content.len() > 262144 {
        return Err("Datei ist zu groß (maximal 256 KB)".to_string());
    }

    let target_dir = format!("{}/{}", base, project);
    let path = format!("{}/docker-compose.yml", target_dir);
    let settings = load_settings();

    if settings.use_ssh {
        let script = format!(
            "mkdir -p {dir} && {{ if [ -e {file} ]; then exit 3; fi; cat > {file}; }}",
            dir = shell_quote(&target_dir),
            file = shell_quote(&path)
        );
        let mut cmd = ssh_settings_command(&settings, &script)?;
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            stdin
                .write_all(content.as_bytes())
                .map_err(|e| format!("Schreiben fehlgeschlagen: {}", e))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("Schreiben fehlgeschlagen: {}", e))?;
        if !output.status.success() {
            if output.status.code() == Some(3) {
                return Err(format!("Dort liegt bereits eine Datei: {}", path));
            }
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!(
                "Anlegen fehlgeschlagen: {}",
                if stderr.is_empty() {
                    "unbekannter Fehler".to_string()
                } else {
                    stderr
                }
            ));
        }
    } else {
        std::fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Ordner konnte nicht angelegt werden: {}", e))?;
        if Path::new(&path).exists() {
            return Err(format!("Dort liegt bereits eine Datei: {}", path));
        }
        std::fs::write(&path, content.as_bytes())
            .map_err(|e| format!("Anlegen fehlgeschlagen: {}", e))?;
    }

    log_event("INFO", format!("Compose-Projekt angelegt: {}", path));
    Ok(path)
}

#[tauri::command]
async fn read_compose_file(path: String) -> Result<ComposeFile, String> {
    let settings = load_settings();
    let docker = client().await?;

    let mut candidates = vec![path.clone()];
    candidates.extend(map_container_path(&docker, &path).await);

    let mut last_error = String::new();
    for candidate in candidates {
        match read_one_file(&settings, &candidate).await {
            Ok(content) => {
                log_event("INFO", format!("Compose-Datei geöffnet: {}", candidate));
                return Ok(ComposeFile {
                    path: candidate,
                    content,
                });
            }
            Err(error) => last_error = error,
        }
    }

    log_event(
        "ERROR",
        format!("Compose-Datei nicht lesbar: {} ({})", path, last_error),
    );
    Err(format!("Datei konnte nicht gelesen werden: {}", last_error))
}

async fn read_one_file(settings: &Settings, path: &str) -> Result<String, String> {
    if settings.use_ssh {
        let command = format!("cat -- {}", shell_quote(path));
        let output = ssh_settings_command(settings, &command)?
            .output()
            .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "unbekannter Fehler".to_string()
            } else {
                stderr
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }
}

async fn is_compose_path(docker: &Docker, path: &str) -> bool {
    let known = compose_paths(docker).await;
    if known.iter().any(|item| item == path) {
        return true;
    }
    for item in known.iter() {
        if map_container_path(docker, item)
            .await
            .iter()
            .any(|candidate| candidate == path)
        {
            return true;
        }
    }

    // .env-Dateien neben einer bekannten Compose-Datei sind erlaubt.
    if path.ends_with(".env") {
        if let Some(parent) = Path::new(path).parent() {
            for item in known.iter() {
                if Path::new(item).parent() == Some(parent) {
                    return true;
                }
            }
        }
    }

    // Eigene Stacks im Arbeitsverzeichnis sind ebenfalls erlaubt.
    let settings = load_settings();
    let base = compose_base_dir(&settings).await;
    if !base.is_empty()
        && path.starts_with(&format!("{}/", base))
        && path.ends_with("docker-compose.yml")
    {
        return true;
    }
    false
}

async fn path_exists(settings: &Settings, path: &str) -> bool {
    if settings.use_ssh {
        let command = format!("test -e {}", shell_quote(path));
        match ssh_settings_command(settings, &command) {
            Ok(mut cmd) => match cmd.output() {
                Ok(output) => output.status.success(),
                Err(_) => false,
            },
            Err(_) => false,
        }
    } else {
        Path::new(path).exists()
    }
}

async fn resolve_existing_path(settings: &Settings, docker: &Docker, path: &str) -> Option<String> {
    let mut candidates = vec![path.to_string()];
    candidates.extend(map_container_path(docker, path).await);
    for candidate in candidates {
        if path_exists(settings, &candidate).await {
            return Some(candidate);
        }
    }
    None
}

#[tauri::command]
async fn apply_compose_project(file: String, project: String) -> Result<String, String> {
    let settings = load_settings();
    let docker = client().await?;

    if !is_compose_path(&docker, &file).await {
        return Err(format!(
            "Diese Datei gehört zu keinem Compose-Projekt: {}",
            file
        ));
    }

    let directory = Path::new(&file)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .ok_or("Projektordner konnte nicht ermittelt werden")?;

    let project = project.trim().to_string();
    if project.is_empty()
        || !project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Projektname fehlt oder enthält unzulässige Zeichen.".to_string());
    }

    // Projektname explizit setzen, sonst leitet compose ihn aus dem Ordnernamen ab
    // und würde bei Portainer-Stacks parallele Container anlegen.
    let script = format!(
        "cd {} && docker compose -p {} -f {} up -d 2>&1",
        shell_quote(&directory),
        shell_quote(&project),
        shell_quote(&file)
    );

    log_event(
        "INFO",
        format!("Compose wird angewendet: {} in {}", file, directory),
    );

    let output = if settings.use_ssh {
        let mut cmd = ssh_settings_command(&settings, &script)?;
        let result = cmd
            .output()
            .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
        let mut text = String::from_utf8_lossy(&result.stdout).to_string();
        let stderr = String::from_utf8_lossy(&result.stderr).trim().to_string();
        if !stderr.is_empty() {
            text.push_str(&format!("{}{}", char::from(10), stderr));
        }
        text
    } else {
        let result = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .output()
            .map_err(|e| format!("Compose-Aufruf fehlgeschlagen: {}", e))?;
        let mut text = String::from_utf8_lossy(&result.stdout).to_string();
        let stderr = String::from_utf8_lossy(&result.stderr).trim().to_string();
        if !stderr.is_empty() {
            text.push_str(&format!("{}{}", char::from(10), stderr));
        }
        text
    };

    let trimmed = output.trim().to_string();
    log_event(
        "INFO",
        format!(
            "Compose angewendet: {}",
            trimmed.replace(char::from(10), " | ")
        ),
    );
    Ok(trimmed)
}

#[tauri::command]
async fn write_compose_file(path: String, content: String) -> Result<String, String> {
    if content.len() > 262144 {
        return Err("Datei ist zu groß (maximal 256 KB)".to_string());
    }
    let settings = load_settings();
    let docker = client().await?;

    // Pfade aus Portainer-Labels zeigen in den Container. Auf den echten
    // Host-Pfad auflösen, damit dort geschrieben wird.
    let path = match resolve_existing_path(&settings, &docker, &path).await {
        Some(resolved) => resolved,
        None => {
            log_event(
                "ERROR",
                format!("Compose-Datei nicht gefunden beim Speichern: {}", path),
            );
            return Err(format!("Datei nicht gefunden: {}", path));
        }
    };

    if !is_compose_path(&docker, &path).await {
        log_event(
            "ERROR",
            format!("Compose-Speichern abgelehnt, Pfad unbekannt: {}", path),
        );
        return Err(format!(
            "Dieser Pfad gehört zu keinem Compose-Projekt: {}",
            path
        ));
    }

    let backup = format!(
        "{}.bak-{}",
        path,
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );

    if settings.use_ssh {
        let command = format!(
            "cp -p -- {} {} 2>/dev/null; cat > {}",
            shell_quote(&path),
            shell_quote(&backup),
            shell_quote(&path)
        );
        let mut cmd = ssh_settings_command(&settings, &command)?;
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            stdin
                .write_all(content.as_bytes())
                .map_err(|e| format!("Schreiben fehlgeschlagen: {}", e))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("Schreiben fehlgeschlagen: {}", e))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!(
                "Speichern fehlgeschlagen: {}",
                if stderr.is_empty() {
                    "unbekannter Fehler".to_string()
                } else {
                    stderr
                }
            ));
        }
    } else {
        let _ = std::fs::copy(&path, &backup);
        std::fs::write(&path, content.as_bytes())
            .map_err(|e| format!("Speichern fehlgeschlagen: {}", e))?;
    }

    log_event(
        "INFO",
        format!("Compose-Datei gespeichert: {} (Backup: {})", path, backup),
    );
    Ok(backup)
}

#[tauri::command]
async fn take_pending_settings() -> bool {
    PENDING_SETTINGS.swap(false, Ordering::SeqCst)
}

#[tauri::command]
async fn get_settings() -> Result<Settings, String> {
    Ok(load_settings())
}

fn describe_settings(settings: &Settings) -> String {
    if settings.use_ssh {
        format!(
            "SSH {}:{} socket={} key={}",
            settings.ssh_host,
            settings.ssh_port,
            settings.ssh_socket,
            settings
                .ssh_key
                .as_deref()
                .filter(|k| !k.trim().is_empty())
                .unwrap_or("(agent/config)")
        )
    } else {
        format!(
            "Host {} (TLS: {})",
            normalize_host(&settings.host),
            settings.tls
        )
    }
}

fn dock_mode(settings: &Settings) -> String {
    match settings.dock_mode.trim() {
        "always" => "always".to_string(),
        "never" => "never".to_string(),
        "window" => "window".to_string(),
        _ => "window".to_string(),
    }
}

fn apply_dock_policy(app: &AppHandle, visible: bool) {
    let policy = if visible {
        tauri::ActivationPolicy::Regular
    } else {
        tauri::ActivationPolicy::Accessory
    };
    if let Err(error) = app.set_activation_policy(policy) {
        log_event("ERROR", format!("Dock-Sichtbarkeit: {}", error));
    }
}

fn apply_dock_mode(app: &AppHandle, mode: &str) {
    match mode {
        "always" => apply_dock_policy(app, true),
        "never" => apply_dock_policy(app, false),
        _ => {
            let window_visible = app
                .get_webview_window("main")
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false);
            apply_dock_policy(app, window_visible);
        }
    }
}

#[tauri::command]
async fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let mut settings = settings;
    settings.host = normalize_host(&settings.host);
    if settings.refresh_secs < 2 {
        settings.refresh_secs = 2;
    }
    store_settings(&settings)?;
    apply_dock_mode(&app, &dock_mode(&settings));
    log_event(
        "INFO",
        format!(
            "Einstellungen gespeichert: {}",
            describe_settings(&settings)
        ),
    );
    stop_tunnel();
    if let Ok(mut guard) = CLIENT.get_or_init(|| Mutex::new(None)).lock() {
        *guard = None;
    }
    let _ = app.emit("docker://refresh", ());
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
struct DetectedSocket {
    socket: String,
    origin: String,
}

fn socket_probe_script() -> &'static str {
    r#"docker context inspect -f '{{.Endpoints.docker.Host}}' 2>/dev/null; for p in /var/run/docker.sock /run/docker.sock "$HOME/.docker/run/docker.sock" /var/run/podman/podman.sock /run/podman/podman.sock "$HOME/.colima/docker.sock"; do if [ -S "$p" ]; then echo "unix://$p"; fi; done"#
}

fn parse_socket_output(stdout: &str, check_local: bool) -> Option<String> {
    for line in stdout.lines() {
        let Some(pos) = line.find("unix://") else {
            continue;
        };
        let rest = &line[pos + "unix://".len()..];
        let candidate: String = rest
            .chars()
            .take_while(|c: &char| {
                c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | '~')
            })
            .collect();
        if candidate.is_empty() {
            continue;
        }
        if !check_local || Path::new(&candidate).exists() {
            return Some(candidate);
        }
    }
    None
}

#[tauri::command]
async fn detect_docker_socket(
    use_ssh: bool,
    ssh_host: String,
    ssh_port: u16,
    ssh_key: Option<String>,
) -> Result<DetectedSocket, String> {
    let script = socket_probe_script();

    if use_ssh {
        if ssh_host.trim().is_empty() {
            return Err("SSH-Ziel fehlt".into());
        }
        let ssh_bin =
            std::env::var("DOCKER_MENUBAR_SSH_BIN").unwrap_or_else(|_| "/usr/bin/ssh".into());
        let mut cmd = Command::new(ssh_bin);
        cmd.arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ConnectTimeout=8")
            .arg("-p")
            .arg(ssh_port.max(1).to_string());
        if let Some(key) = ssh_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            let path = expand_tilde(key);
            if !Path::new(&path).exists() {
                return Err(format!("SSH-Schlüssel nicht gefunden: {}", path));
            }
            cmd.arg("-i").arg(&path).arg("-o").arg("IdentitiesOnly=yes");
        }
        cmd.arg(ssh_host.trim()).arg(script);

        let output = cmd
            .output()
            .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let socket = parse_socket_output(&stdout, false).ok_or_else(|| {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stderr.is_empty() {
                "Auf dem Server wurde kein Docker-Socket gefunden.".to_string()
            } else {
                format!("Kein Docker-Socket gefunden. ssh meldet: {}", stderr)
            }
        })?;
        log_event(
            "INFO",
            format!("Socket auf {} erkannt: {}", ssh_host.trim(), socket),
        );
        return Ok(DetectedSocket {
            socket,
            origin: format!("SSH {}", ssh_host.trim()),
        });
    }

    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .output()
        .map_err(|e| format!("Suche fehlgeschlagen: {}", e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let socket = parse_socket_output(&stdout, true)
        .ok_or("Lokal wurde kein Docker-Socket gefunden. Läuft Docker Desktop?".to_string())?;
    log_event("INFO", format!("Lokaler Socket erkannt: {}", socket));
    Ok(DetectedSocket {
        socket: socket.clone(),
        origin: "lokal".to_string(),
    })
}

#[derive(Debug, Clone, Serialize)]
struct DockerUpdate {
    current: String,
    available: String,
    update_available: bool,
    can_update: bool,
    hint: String,
}

fn normalize_version(raw: &str) -> String {
    let without_epoch = match raw.split_once(':') {
        Some((epoch, rest)) if epoch.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
        _ => raw.to_string(),
    };
    without_epoch
        .split('-')
        .next()
        .unwrap_or(&without_epoch)
        .trim()
        .to_string()
}

fn version_parts(raw: &str) -> Vec<u64> {
    raw.split('.')
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn is_newer(candidate: &str, current: &str) -> bool {
    let a = version_parts(candidate);
    let b = version_parts(current);
    for index in 0..a.len().max(b.len()) {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

async fn ssh_capture(settings: &Settings, scripts: &str) -> Result<String, String> {
    let mut cmd = ssh_settings_command(settings, scripts)?;
    cmd.stdin(Stdio::null());
    let output = cmd
        .output()
        .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() && stdout.trim().is_empty() {
        return Err(if stderr.trim().is_empty() {
            "Befehl auf dem Server fehlgeschlagen".to_string()
        } else {
            stderr.trim().to_string()
        });
    }
    Ok(stdout)
}

fn brew_cask_installed() -> bool {
    [
        "/opt/homebrew/Caskroom/stackharbor",
        "/usr/local/Caskroom/stackharbor",
    ]
    .iter()
    .any(|path| Path::new(path).exists())
}

#[derive(Debug, Clone, Serialize)]
struct AppUpdate {
    current: String,
    latest: String,
    url: String,
    update_available: bool,
    brew: bool,
}

#[tauri::command]
async fn check_app_update() -> Result<AppUpdate, String> {
    let output = Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--max-time",
            "12",
            "-H",
            "Accept: application/vnd.github+json",
            "https://api.github.com/repos/Locutus1988/stackharbor/releases/latest",
        ])
        .output()
        .map_err(|e| format!("GitHub nicht erreichbar: {}", e))?;

    if !output.status.success() {
        return Err("GitHub nicht erreichbar".to_string());
    }

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("Antwort unlesbar: {}", e))?;
    let latest = json
        .get("tag_name")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim_start_matches('v')
        .to_string();
    let url = json
        .get("html_url")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let current = env!("CARGO_PKG_VERSION").to_string();

    Ok(AppUpdate {
        update_available: is_newer(&latest, &current),
        latest,
        current,
        url,
        brew: brew_cask_installed(),
    })
}

#[tauri::command]
async fn install_app_update(app: AppHandle, latest: String) -> Result<String, String> {
    let version = latest.trim().trim_start_matches('v').to_string();
    if version.is_empty() {
        return Err("Version fehlt".to_string());
    }

    if brew_cask_installed() {
        let script = format!(
            "sleep 1; /opt/homebrew/bin/brew update; /opt/homebrew/bin/brew upgrade --cask locutus1988/stackharbor/stackharbor; /usr/bin/open -a /Applications/Stackharbor.app"
        );
        Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "nohup /bin/sh -c {} >> /tmp/stackharbor-update.log 2>&1 &",
                shell_quote(&script)
            ))
            .spawn()
            .map_err(|e| format!("Update konnte nicht gestartet werden: {}", e))?;

        log_event(
            "INFO",
            format!("App-Update über Homebrew gestartet: {}", version),
        );
        app.exit(0);
        return Ok("Update läuft, Stackharbor startet gleich neu".to_string());
    }

    let file = format!("Stackharbor_{}_aarch64.dmg", version);
    let url = format!(
        "https://github.com/Locutus1988/stackharbor/releases/download/v{}/{}",
        version, file
    );
    let target = dirs::download_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(&file);

    let status = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--max-time", "300", "-o"])
        .arg(&target)
        .arg(&url)
        .status()
        .map_err(|e| format!("Download fehlgeschlagen: {}", e))?;

    if !status.success() {
        return Err("Download fehlgeschlagen".to_string());
    }

    let _ = Command::new("/usr/bin/open").arg(&target).spawn();
    log_event(
        "INFO",
        format!("App-Update heruntergeladen: {}", target.display()),
    );
    Ok(format!("DMG gespeichert unter {}", target.display()))
}

#[tauri::command]
async fn check_docker_update() -> Result<DockerUpdate, String> {
    let docker = client().await?;
    let version = docker
        .version()
        .await
        .map_err(|e| log_err("check_docker_update", e))?;
    let current = version.version.unwrap_or_default();
    let settings = load_settings();

    if !settings.use_ssh {
        return Ok(DockerUpdate {
            current: current.clone(),
            available: current,
            update_available: false,
            can_update: false,
            hint: "Docker Desktop aktualisiert sich über die eigene App. Diese Funktion gilt für Linux-Server per SSH.".to_string(),
        });
    }

    let policy = ssh_capture(
        &settings,
        "LC_ALL=C apt-cache policy docker-ce 2>/dev/null; apt-cache policy docker-ce 2>/dev/null",
    )
    .await?;
    let candidate = policy
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            line.strip_prefix("Candidate:")
                .or_else(|| line.strip_prefix("Installationskandidat:"))
        })
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "(none)")
        .map(normalize_version)
        .next()
        .unwrap_or_default();

    let sudo_ok = ssh_capture(&settings, "sudo -n true 2>/dev/null && echo yes || echo no")
        .await
        .unwrap_or_else(|_| "no".to_string())
        .contains("yes");

    if candidate.is_empty() {
        return Ok(DockerUpdate {
            current,
            available: String::new(),
            update_available: false,
            can_update: false,
            hint: "Auf dem Server wurde kein apt-Paket docker-ce gefunden. Die App kann Docker dort nicht automatisch aktualisieren.".to_string(),
        });
    }

    let update_available = is_newer(&candidate, &current);
    let hint = if !update_available {
        "Docker ist auf dem neuesten Stand.".to_string()
    } else if !sudo_ok {
        "Für die Installation ist sudo ohne Passwort nötig. Richte auf dem Server einen NOPASSWD-Eintrag für apt-get ein oder aktualisiere von Hand.".to_string()
    } else {
        "Die Aktualisierung installiert die neuesten docker-ce-Pakete und startet den Dienst neu. Laufende Container werden dabei neu gestartet.".to_string()
    };

    log_event(
        "INFO",
        format!(
            "Docker-Update-Prüfung: installiert {}, verfügbar {}",
            current, candidate
        ),
    );

    Ok(DockerUpdate {
        current,
        available: candidate,
        update_available,
        can_update: sudo_ok,
        hint,
    })
}

#[tauri::command]
async fn update_docker(password: Option<String>) -> Result<String, String> {
    let settings = load_settings();
    if !settings.use_ssh {
        return Err("Automatische Updates laufen nur über SSH auf Linux-Servern.".to_string());
    }

    let secret = password.unwrap_or_default();
    let use_password = !secret.trim().is_empty();
    let sudo_auth = if use_password {
        "sudo -S -p ''"
    } else {
        "sudo -n"
    };

    let script = format!(
        "{auth} -v 2>&1 && sudo -n apt-get update -qq 2>&1; sudo -n DEBIAN_FRONTEND=noninteractive apt-get install -y --only-upgrade docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin 2>&1; XDG_RUNTIME_DIR=/run/user/$(id -u) systemctl --user restart docker 2>&1 || true; docker version --format '{{{{.Server.Version}}}}' 2>&1",
        auth = sudo_auth
    );

    log_event("INFO", "Docker-Update gestartet");

    let mut cmd = ssh_settings_command(&settings, &script)?;
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.stdin(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("ssh konnte nicht gestartet werden: {}", e))?;

    if use_password {
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            let _ = stdin.write_all(format!("{}{}", secret, char::from(10)).as_bytes());
            let _ = stdin.flush();
        }
    }
    // stdin schließen, damit sudo nicht auf weitere Eingaben wartet
    drop(child.stdin.take());

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Update fehlgeschlagen: {}", e))?;

    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        text.push_str(&format!("{}{}", char::from(10), stderr));
    }

    if let Ok(mut guard) = CLIENT.get_or_init(|| Mutex::new(None)).lock() {
        *guard = None;
    }
    stop_tunnel();

    let trimmed = text.trim().to_string();
    if !output.status.success() && trimmed.contains("incorrect password") {
        log_event("ERROR", "Docker-Update: sudo-Passwort abgelehnt");
        return Err("sudo hat das Passwort abgelehnt.".to_string());
    }
    log_event("INFO", format!("Docker-Update beendet: {}", trimmed));
    Ok(trimmed)
}

#[tauri::command]
async fn docker_status() -> Result<DockerStatus, String> {
    let docker = client().await?;
    let settings = load_settings();
    let version = docker
        .version()
        .await
        .map_err(|e| log_err("docker_status", e))?;
    let info = docker
        .info()
        .await
        .map_err(|e| log_err("docker_status", e))?;
    let status = DockerStatus {
        version: version.version.unwrap_or_default(),
        api_version: version.api_version.unwrap_or_default(),
        os: version.os.unwrap_or_default(),
        running: info.containers_running.unwrap_or(0),
        paused: info.containers_paused.unwrap_or(0),
        stopped: info.containers_stopped.unwrap_or(0),
        images: info.images.unwrap_or(0),
        cpu: info.ncpu.unwrap_or(0) as i64,
        mem_total: info.mem_total.unwrap_or(0),
        host: settings.host,
    };
    Ok(status)
}

#[tauri::command]
async fn list_containers() -> Result<Vec<ContainerDto>, String> {
    let docker = client().await?;
    let settings = load_settings();
    let options = ListContainersOptionsBuilder::default()
        .all(settings.show_stopped)
        .build();
    let list = docker
        .list_containers(Some(options))
        .await
        .map_err(|e| log_err("list_containers", e))?;
    let mut items: Vec<ContainerDto> = list.into_iter().map(to_dto).collect();
    items.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "running" => 0,
            "paused" => 1,
            "restarting" => 2,
            _ => 3,
        };
        rank(&a.state)
            .cmp(&rank(&b.state))
            .then(a.name.cmp(&b.name))
    });
    Ok(items)
}

#[tauri::command]
async fn container_action(id: String, action: String) -> Result<String, String> {
    let docker = client().await?;
    log_event(
        "INFO",
        format!(
            "Container {}: Aktion {}",
            id.chars().take(12).collect::<String>(),
            action
        ),
    );
    let outcome = match action.as_str() {
        "start" => docker.start_container(&id, None).await.map(|_| "gestartet"),
        "stop" => {
            let timeout = load_settings().stop_timeout.clamp(1, 300) as i32;
            docker
                .stop_container(
                    &id,
                    Some(StopContainerOptionsBuilder::default().t(timeout).build()),
                )
                .await
                .map(|_| "gestoppt")
        }
        "restart" => docker
            .restart_container(&id, None)
            .await
            .map(|_| "neu gestartet"),
        "pause" => docker.pause_container(&id).await.map(|_| "pausiert"),
        "unpause" => docker.unpause_container(&id).await.map(|_| "fortgesetzt"),
        "remove" => docker
            .remove_container(
                &id,
                Some(RemoveContainerOptionsBuilder::default().force(true).build()),
            )
            .await
            .map(|_| "entfernt"),
        other => return Err(format!("Unbekannte Aktion: {}", other)),
    };
    if let Err(error) = &outcome {
        log_event(
            "ERROR",
            format!(
                "Container {}: {} fehlgeschlagen: {}",
                id.chars().take(12).collect::<String>(),
                action,
                error
            ),
        );
    }
    outcome
        .map(|text| text.to_string())
        .map_err(|e| log_err("container_action", e))
}

#[tauri::command]
async fn container_state(id: String) -> Result<String, String> {
    let docker = client().await?;
    let info = docker
        .inspect_container(&id, None)
        .await
        .map_err(|e| log_err("container_state", e))?;
    Ok(info
        .state
        .and_then(|state| state.status)
        .map(|status| format!("{:?}", status).to_lowercase())
        .unwrap_or_default())
}

#[tauri::command]
async fn container_logs(id: String, tail: Option<u32>) -> Result<String, String> {
    let docker = client().await?;
    let tail = tail.unwrap_or(400).to_string();
    let options = LogsOptionsBuilder::default()
        .stdout(true)
        .stderr(true)
        .timestamps(true)
        .tail(tail.as_str())
        .build();
    let mut stream = docker.logs(&id, Some(options));
    let mut out = String::new();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(log) => out.push_str(&String::from_utf8_lossy(&log.into_bytes())),
            Err(e) => return Err(log_err("container_logs", e)),
        }
    }
    if out.is_empty() {
        out.push_str("(Keine Log-Ausgabe)");
    }
    Ok(out)
}

#[tauri::command]
async fn container_inspect(id: String) -> Result<String, String> {
    let docker = client().await?;
    let info = docker
        .inspect_container(&id, None)
        .await
        .map_err(|e| log_err("container_inspect", e))?;
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

#[tauri::command]
async fn container_stats(id: String) -> Result<StatsDto, String> {
    let docker = client().await?;
    let options = StatsOptionsBuilder::default()
        .stream(false)
        .one_shot(true)
        .build();
    let mut stream = docker.stats(&id, Some(options));
    let stats = match stream.next().await {
        Some(Ok(s)) => s,
        Some(Err(e)) => return Err(log_err("container_stats", e)),
        None => return Err("Keine Statistiken verfügbar".into()),
    };

    let cpu_total = stats
        .cpu_stats
        .as_ref()
        .and_then(|c| c.cpu_usage.as_ref())
        .and_then(|u| u.total_usage)
        .unwrap_or(0);
    let pre_total = stats
        .precpu_stats
        .as_ref()
        .and_then(|c| c.cpu_usage.as_ref())
        .and_then(|u| u.total_usage)
        .unwrap_or(0);
    let system = stats
        .cpu_stats
        .as_ref()
        .and_then(|c| c.system_cpu_usage)
        .unwrap_or(0);
    let pre_system = stats
        .precpu_stats
        .as_ref()
        .and_then(|c| c.system_cpu_usage)
        .unwrap_or(0);
    let cpus = stats
        .cpu_stats
        .as_ref()
        .and_then(|c| c.online_cpus)
        .or_else(|| {
            stats
                .cpu_stats
                .as_ref()
                .and_then(|c| c.cpu_usage.as_ref())
                .and_then(|u| u.percpu_usage.as_ref())
                .map(|v| v.len() as u32)
        })
        .unwrap_or(1)
        .max(1);
    let cpu_delta = cpu_total.saturating_sub(pre_total) as f64;
    let system_delta = system.saturating_sub(pre_system) as f64;
    let cpu_percent = if system_delta > 0.0 && cpu_delta > 0.0 {
        (cpu_delta / system_delta) * cpus as f64 * 100.0
    } else {
        0.0
    };

    let mem_usage = stats
        .memory_stats
        .as_ref()
        .and_then(|m| m.usage)
        .unwrap_or(0);
    let mem_limit = stats
        .memory_stats
        .as_ref()
        .and_then(|m| m.limit)
        .unwrap_or(0);
    let mem_percent = if mem_limit > 0 {
        (mem_usage as f64 / mem_limit as f64) * 100.0
    } else {
        0.0
    };

    let (mut rx, mut tx) = (0u64, 0u64);
    if let Some(nets) = stats.networks.as_ref() {
        for n in nets.values() {
            rx += n.rx_bytes.unwrap_or(0);
            tx += n.tx_bytes.unwrap_or(0);
        }
    }

    Ok(StatsDto {
        cpu_percent,
        mem_usage,
        mem_limit,
        mem_percent,
        net_rx: rx,
        net_tx: tx,
        pids: stats.num_procs.unwrap_or(0) as u64,
    })
}

#[tauri::command]
async fn list_images() -> Result<Vec<ImageDto>, String> {
    let docker = client().await?;
    let options = ListImagesOptionsBuilder::default().all(true).build();
    let list = docker
        .list_images(Some(options))
        .await
        .map_err(|e| log_err("list_images", e))?;
    let mut items: Vec<ImageDto> = list
        .into_iter()
        .map(|i| ImageDto {
            id: i.id,
            tags: i.repo_tags,
            size: i.size,
            created: i.created,
            containers: i.containers,
        })
        .collect();
    items.sort_by(|a, b| b.created.cmp(&a.created));
    Ok(items)
}

#[tauri::command]
async fn remove_image(id: String) -> Result<(), String> {
    let docker = client().await?;
    docker
        .remove_image(
            &id,
            Some(RemoveImageOptionsBuilder::default().force(true).build()),
            None,
        )
        .await
        .map(|_| ())
        .map_err(|e| log_err("remove_image", e))
}

#[tauri::command]
async fn prune_images() -> Result<String, String> {
    let docker = client().await?;
    let result = docker
        .prune_images(Some(PruneImagesOptionsBuilder::default().build()))
        .await
        .map_err(|e| log_err("prune_images", e))?;
    let freed = result.space_reclaimed.unwrap_or(0);
    Ok(format!("{:.1} MB freigegeben", freed as f64 / 1_048_576.0))
}

#[derive(Debug, Clone, Serialize)]
struct UpdateInfo {
    id: String,
    tag: String,
    current: Option<String>,
    remote: Option<String>,
    update: bool,
    error: Option<String>,
}

#[tauri::command]
async fn check_image_updates(app: AppHandle) -> Result<Vec<UpdateInfo>, String> {
    let docker = client().await?;
    let list = docker
        .list_images(Some(ListImagesOptionsBuilder::default().all(true).build()))
        .await
        .map_err(|e| log_err("check_image_updates", e))?;

    let mut jobs: Vec<(String, String, Vec<String>)> = Vec::new();
    for image in list {
        for tag in image.repo_tags.iter().filter(|t| !t.starts_with("<none")) {
            let repo = tag.split(':').next().unwrap_or(tag).to_string();
            let locals: Vec<String> = image
                .repo_digests
                .iter()
                .filter(|d| d.starts_with(&format!("{}@", repo)))
                .filter_map(|d| d.split('@').nth(1).map(|v| v.to_string()))
                .collect();
            jobs.push((image.id.clone(), tag.clone(), locals));
        }
    }

    // Registry-Abfragen laufen parallel, damit die Ansicht schnell gefüllt ist.
    let checked: Vec<UpdateInfo> =
        futures_util::stream::iter(jobs.into_iter().map(|(id, tag, locals)| {
            let docker = docker.clone();
            let app = app.clone();
            async move {
                let result = match docker.inspect_registry_image(&tag, None).await {
                    Ok(info) => {
                        let remote = info.descriptor.digest.clone();
                        let update = match &remote {
                            Some(remote) => !locals.iter().any(|local| local == remote),
                            None => false,
                        };
                        UpdateInfo {
                            id,
                            tag,
                            current: locals.first().cloned(),
                            remote,
                            update,
                            error: None,
                        }
                    }
                    Err(e) => UpdateInfo {
                        id,
                        tag,
                        current: locals.first().cloned(),
                        remote: None,
                        update: false,
                        error: Some(friendly(e.to_string())),
                    },
                };
                let _ = app.emit("update://checked", result.clone());
                result
            }
        }))
        .buffer_unordered(6)
        .collect()
        .await;

    let mut results = checked;
    results.sort_by(|a, b| a.tag.cmp(&b.tag));

    let available = results.iter().filter(|r| r.update).count();
    let failed = results.iter().filter(|r| r.error.is_some()).count();
    log_event(
        "INFO",
        format!(
            "Update-Prüfung: {} Tags geprüft, {} mit Update, {} Fehler",
            results.len(),
            available,
            failed
        ),
    );
    for item in results.iter().filter(|r| r.error.is_some()) {
        log_event(
            "ERROR",
            format!(
                "Update-Prüfung {}: {}",
                item.tag,
                item.error.clone().unwrap_or_default()
            ),
        );
    }
    Ok(results)
}

#[tauri::command]
async fn pull_tag(docker: &Docker, name: &str, app: Option<&AppHandle>) -> Result<u64, String> {
    let (image, tag) = match name.rsplit_once(':') {
        Some((i, t)) if !t.contains('/') => (i.to_string(), t.to_string()),
        _ => (name.to_string(), "latest".to_string()),
    };
    let options = CreateImageOptionsBuilder::default()
        .from_image(image.as_str())
        .tag(tag.as_str())
        .build();
    let mut stream = docker.create_image(Some(options), None, None);
    let mut layers = 0;
    while let Some(item) = stream.next().await {
        match item {
            Ok(info) => {
                if let Some(status) = info.status {
                    if status.contains("Pull complete") || status.contains("Downloaded") {
                        layers += 1;
                    }
                    if let Some(app) = app {
                        let _ = app.emit(
                            "pull://progress",
                            serde_json::json!({ "name": name, "status": status }),
                        );
                    }
                }
            }
            Err(e) => return Err(log_err("pull_image", e)),
        }
    }
    Ok(layers)
}

async fn outdated_tags(docker: &Docker) -> Vec<String> {
    let Ok(list) = docker
        .list_images(Some(ListImagesOptionsBuilder::default().all(true).build()))
        .await
    else {
        return Vec::new();
    };
    let mut tags = Vec::new();
    for image in list {
        for tag in image.repo_tags.iter().filter(|t| !t.starts_with("<none")) {
            let repo = tag.split(':').next().unwrap_or(tag).to_string();
            let locals: Vec<String> = image
                .repo_digests
                .iter()
                .filter(|d| d.starts_with(&format!("{}@", repo)))
                .filter_map(|d| d.split('@').nth(1).map(|v| v.to_string()))
                .collect();
            if let Ok(info) = docker.inspect_registry_image(tag, None).await {
                if let Some(remote) = info.descriptor.digest {
                    let outdated = !locals.iter().any(|local| local == &remote);
                    if outdated {
                        tags.push(tag.clone());
                    }
                }
            }
        }
    }
    tags
}

#[tauri::command]
async fn pull_outdated_images(app: AppHandle) -> Result<String, String> {
    let docker = client().await?;
    let tags = outdated_tags(&docker).await;
    if tags.is_empty() {
        return Ok("Alle Images sind bereits aktuell".to_string());
    }

    log_event(
        "INFO",
        format!("Sammel-Update gestartet: {} Images", tags.len()),
    );

    let mut updated = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for tag in &tags {
        let _ = app.emit(
            "pull://progress",
            serde_json::json!({ "name": tag, "status": "aktualisiere…" }),
        );
        match pull_tag(&docker, tag, Some(&app)).await {
            Ok(_) => {
                updated += 1;
                log_event("INFO", format!("Sammel-Update: {} aktualisiert", tag));
            }
            Err(error) => {
                log_event(
                    "ERROR",
                    format!("Sammel-Update fehlgeschlagen für {}: {}", tag, error),
                );
                failures.push(format!("{} ({})", tag, error));
            }
        }
    }

    let _ = app.emit(
        "pull://progress",
        serde_json::json!({ "name": "", "status": "" }),
    );

    if failures.is_empty() {
        Ok(format!("{} Images aktualisiert", updated))
    } else if updated == 0 {
        Err(format!("Kein Image aktualisiert: {}", failures.join(", ")))
    } else {
        Ok(format!(
            "{} aktualisiert, {} fehlgeschlagen: {}",
            updated,
            failures.len(),
            failures.join(", ")
        ))
    }
}

#[tauri::command]
async fn pull_image(app: AppHandle, name: String) -> Result<String, String> {
    let docker = client().await?;
    log_event("INFO", format!("Image-Pull gestartet: {}", name));
    let layers = pull_tag(&docker, &name, Some(&app)).await?;
    log_event(
        "INFO",
        format!("Image-Pull abgeschlossen: {} ({} Schritte)", name, layers),
    );
    Ok(format!("{} aktualisiert ({} Schritte)", name, layers))
}

#[tauri::command]
async fn create_network(
    name: String,
    driver: String,
    internal: bool,
    subnet: String,
) -> Result<String, String> {
    let docker = client().await?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name fehlt".to_string());
    }
    if trimmed.contains(char::is_whitespace) {
        return Err("Der Name darf keine Leerzeichen enthalten.".to_string());
    }

    let mut request = bollard::models::NetworkCreateRequest::default();
    request.name = trimmed.to_string();
    request.driver = Some(if driver.trim().is_empty() {
        "bridge".to_string()
    } else {
        driver.trim().to_string()
    });
    request.internal = Some(internal);

    let subnet = subnet.trim();
    if !subnet.is_empty() {
        request.ipam = Some(bollard::models::Ipam {
            config: Some(vec![bollard::models::IpamConfig {
                subnet: Some(subnet.to_string()),
                ..Default::default()
            }]),
            ..Default::default()
        });
    }

    let created = docker
        .create_network(request)
        .await
        .map_err(|e| log_err("create_network", e))?;
    let id = created.id;
    log_event("INFO", format!("Netzwerk angelegt: {} ({})", trimmed, id));
    Ok(id)
}

#[tauri::command]
async fn remove_network(name: String) -> Result<(), String> {
    let docker = client().await?;
    docker
        .remove_network(&name)
        .await
        .map_err(|e| log_err("remove_network", e))?;
    log_event("INFO", format!("Netzwerk entfernt: {}", name));
    Ok(())
}

#[tauri::command]
async fn connect_network(network: String, container: String) -> Result<(), String> {
    let docker = client().await?;
    let request = bollard::models::NetworkConnectRequest {
        container: container.clone(),
        endpoint_config: None,
    };
    docker
        .connect_network(&network, request)
        .await
        .map_err(|e| log_err("connect_network", e))?;
    log_event(
        "INFO",
        format!("Container {} mit Netzwerk {} verbunden", container, network),
    );
    Ok(())
}

#[tauri::command]
async fn disconnect_network(network: String, container: String) -> Result<(), String> {
    let docker = client().await?;
    let request = bollard::models::NetworkDisconnectRequest {
        container: container.clone(),
        force: Some(true),
    };
    docker
        .disconnect_network(&network, request)
        .await
        .map_err(|e| log_err("disconnect_network", e))?;
    log_event(
        "INFO",
        format!("Container {} von Netzwerk {} getrennt", container, network),
    );
    Ok(())
}

#[tauri::command]
async fn list_networks() -> Result<Vec<NetworkDto>, String> {
    let docker = client().await?;
    let list = docker
        .list_networks(None)
        .await
        .map_err(|e| log_err("list_networks", e))?;
    let mut usage: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if let Ok(containers) = docker
        .list_containers(Some(
            ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
    {
        for c in containers {
            if let Some(nets) = c.network_settings.and_then(|n| n.networks) {
                for name in nets.keys() {
                    *usage.entry(name.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    let mut items: Vec<NetworkDto> = list
        .into_iter()
        .map(|n| {
            let name = n.name.unwrap_or_default();
            NetworkDto {
                id: n.id.unwrap_or_default(),
                containers: usage.get(&name).copied().unwrap_or(0),
                name,
                driver: n.driver.unwrap_or_default(),
                scope: n.scope.unwrap_or_default(),
                internal: n.internal.unwrap_or(false),
            }
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

fn friendly(raw: String) -> String {
    if raw.contains("Connection refused") || raw.contains("error trying to connect") {
        return format!(
            "Docker ist nicht erreichbar. Läuft der Docker-Daemon? ({})",
            raw
        );
    }
    if raw.contains("No such file or directory") {
        return format!(
            "Docker-Socket nicht gefunden. Prüfe den Host in den Einstellungen. ({})",
            raw
        );
    }

    // Über SSH sagen hyper-Fehler wenig aus. Die ssh-Ausgabe nennt den Grund,
    // etwa einen nicht erreichbaren Socket-Pfad auf dem Server.
    let ssh_related = raw.contains("SendRequest")
        || raw.contains("connection error")
        || raw.contains("channel")
        || raw.contains("IncompleteMessage")
        || raw.contains("(Connect)");
    if ssh_related {
        let settings = load_settings();
        if settings.use_ssh {
            // Tunnel und Client-Cache verwerfen, damit der nächste Versuch
            // den Tunnel neu aufbaut.
            stop_tunnel();
            if let Ok(mut guard) = CLIENT.get_or_init(|| Mutex::new(None)).lock() {
                *guard = None;
            }
            let detail = read_ssh_log();
            if raw.contains("(Connect)") {
                return "SSH-Tunnel ist gerade nicht aktiv, die App baut ihn automatisch neu auf."
                    .to_string();
            }
            if !detail.is_empty() {
                return format!(
                    "SSH-Tunnel steht, aber der Docker-Socket auf dem Server antwortet nicht ({}). Prüfe den Socket-Pfad in den Einstellungen, meist /var/run/docker.sock.",
                    detail
                );
            }
            return format!(
                "SSH-Tunnel steht, aber der Docker-Socket auf dem Server antwortet nicht. Prüfe den Socket-Pfad in den Einstellungen. ({})",
                raw
            );
        }
    }
    raw
}

// ---------------------------------------------------------------------------
// Menüleisten-Integration
// ---------------------------------------------------------------------------

fn show_window(app: &AppHandle) {
    if dock_mode(&load_settings()) != "never" {
        apply_dock_policy(app, true);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn short_error(raw: &str) -> String {
    let first = raw.lines().next().unwrap_or(raw).trim();
    clip(first, 70)
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        format!("{}…", text.chars().take(max).collect::<String>())
    } else {
        text.to_string()
    }
}

fn state_marker(state: &str) -> &'static str {
    match state {
        "running" => "🟢",
        "paused" | "restarting" => "🟡",
        "exited" | "dead" => "🔴",
        _ => "⚪",
    }
}

fn state_text(state: &str) -> &'static str {
    match state {
        "running" => "läuft",
        "exited" => "gestoppt",
        "paused" => "pausiert",
        "restarting" => "startet neu",
        "created" => "angelegt",
        "dead" => "dead",
        _ => "unbekannt",
    }
}

enum TrayNode {
    Item(MenuItem<Wry>),
    Sep(PredefinedMenuItem<Wry>),
    Sub(Submenu<Wry>),
}

fn refresh_tray(
    app: &AppHandle,
    status: Option<&DockerStatus>,
    containers: Option<&[ContainerDto]>,
    error: Option<&str>,
) {
    let settings = load_settings();
    let tray = match app.tray_by_id("docker") {
        Some(t) => t,
        None => return,
    };

    let running = status.map(|s| s.running).unwrap_or(0);
    let stopped = status.map(|s| s.stopped).unwrap_or(0);

    if status.is_some() {
        if settings.tray_title {
            let _ = tray.set_title(Some(format!("{}/{}", running, running + stopped)));
        } else {
            let _ = tray.set_title(None::<&str>);
        }
        let _ = tray.set_tooltip(Some(format!(
            "Docker {} · {} laufend, {} gestoppt",
            status.map(|s| s.version.clone()).unwrap_or_default(),
            running,
            stopped
        )));
    } else {
        let _ = tray.set_title(Some("–"));
        let _ = tray.set_tooltip(Some("Docker nicht erreichbar"));
    }

    let mut nodes: Vec<TrayNode> = Vec::new();
    let mut refs: Vec<&dyn IsMenuItem<Wry>> = Vec::new();

    let header = match status {
        Some(s) => {
            let run_marker = if running > 0 { "🟢" } else { "⚪" };
            let stop_marker = if stopped > 0 { "🔴" } else { "⚪" };
            format!(
                "{} {} laufend · {} {} gestoppt · Docker {}",
                run_marker, running, stop_marker, stopped, s.version
            )
        }
        None => "🔴 Keine Verbindung".to_string(),
    };

    // Menü nur neu bauen, wenn sich der Inhalt geändert hat. Ein Neuaufbau
    // schließt ein gerade geöffnetes Menü.
    let list_for_signature = containers.unwrap_or(&[]);
    let signature = format!(
        "{}|{}|{}",
        header,
        error.unwrap_or(""),
        list_for_signature
            .iter()
            .map(|c| format!("{}:{}:{}", c.id, c.name, c.state))
            .collect::<Vec<_>>()
            .join(",")
    );
    let menu_changed = {
        let last = TRAY_SIGNATURE.get_or_init(|| Mutex::new(String::new()));
        match last.lock() {
            Ok(guard) => guard.as_str() != signature.as_str(),
            Err(_) => true,
        }
    };
    if let Ok(item) = MenuItem::with_id(app, "status", header, false, None::<&str>) {
        nodes.push(TrayNode::Item(item));
    }
    if let Some(message) = error {
        if let Ok(item) = MenuItem::with_id(app, "error", clip(message, 58), false, None::<&str>) {
            nodes.push(TrayNode::Item(item));
        }
    }
    if let Ok(sep) = PredefinedMenuItem::separator(app) {
        nodes.push(TrayNode::Sep(sep));
    }

    let list = containers.unwrap_or(&[]);
    let limit = 12usize;
    for c in list.iter().take(limit) {
        let is_running = c.state == "running";
        let dot = state_marker(&c.state);
        let label = format!(
            "{}  {}  ·  {}",
            dot,
            clip(&c.name, 22),
            state_text(&c.state)
        );
        let state_action = if is_running { "stop" } else { "start" };
        let action_label = if is_running { "Stoppen" } else { "Starten" };
        let action_id = format!("ctr:{}:{}", state_action, c.id);

        let mut sub_items: Vec<MenuItem<Wry>> = Vec::new();
        if let Ok(i) = MenuItem::with_id(app, action_id, action_label, true, None::<&str>) {
            sub_items.push(i);
        }
        if is_running {
            if let Ok(i) = MenuItem::with_id(
                app,
                format!("ctr:restart:{}", c.id),
                "Neu starten",
                true,
                None::<&str>,
            ) {
                sub_items.push(i);
            }
        }
        if let Ok(i) = MenuItem::with_id(
            app,
            format!("ctr:logs:{}", c.id),
            "Logs anzeigen",
            true,
            None::<&str>,
        ) {
            sub_items.push(i);
        }
        if let Ok(i) = MenuItem::with_id(app, "show", "Fenster öffnen", true, None::<&str>) {
            sub_items.push(i);
        }

        let sub_refs: Vec<&dyn IsMenuItem<Wry>> = sub_items
            .iter()
            .map(|i| i as &dyn IsMenuItem<Wry>)
            .collect();
        if let Ok(submenu) = Submenu::with_items(app, label, true, &sub_refs) {
            nodes.push(TrayNode::Sub(submenu));
        }
    }

    if list.is_empty() {
        let text = if status.is_some() {
            "Keine Container vorhanden"
        } else {
            "Keine Container – Verbindung prüfen"
        };
        if let Ok(item) = MenuItem::with_id(app, "empty", text, false, None::<&str>) {
            nodes.push(TrayNode::Item(item));
        }
    } else if list.len() > limit {
        if let Ok(item) = MenuItem::with_id(
            app,
            "show",
            format!("Weitere {} Container im Fenster", list.len() - limit),
            true,
            None::<&str>,
        ) {
            nodes.push(TrayNode::Item(item));
        }
    }

    if let Ok(sep) = PredefinedMenuItem::separator(app) {
        nodes.push(TrayNode::Sep(sep));
    }
    if let Ok(item) = MenuItem::with_id(app, "show", "Fenster anzeigen", true, Some("Cmd+O")) {
        nodes.push(TrayNode::Item(item));
    }
    if let Ok(item) = MenuItem::with_id(app, "refresh", "Aktualisieren", true, Some("Cmd+R")) {
        nodes.push(TrayNode::Item(item));
    }
    if let Ok(item) = MenuItem::with_id(app, "settings", "Einstellungen…", true, Some("Cmd+,")) {
        nodes.push(TrayNode::Item(item));
    }
    if let Ok(item) = MenuItem::with_id(app, "quit", "Beenden", true, Some("Cmd+Q")) {
        nodes.push(TrayNode::Item(item));
    }

    for node in nodes.iter() {
        match node {
            TrayNode::Item(item) => refs.push(item),
            TrayNode::Sep(sep) => refs.push(sep),
            TrayNode::Sub(sub) => refs.push(sub),
        }
    }

    if menu_changed {
        if let Ok(menu) = Menu::with_items(app, &refs) {
            let _ = tray.set_menu(Some(menu));
            if let Ok(mut guard) = TRAY_SIGNATURE
                .get_or_init(|| Mutex::new(String::new()))
                .lock()
            {
                *guard = signature;
            }
        }
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    let menu = Menu::with_items(
        app,
        &[&MenuItem::with_id(
            app,
            "show",
            "Fenster anzeigen",
            true,
            None::<&str>,
        )?],
    )?;

    TrayIconBuilder::with_id("docker")
        .icon_templated(icon)
        .tooltip("Stackharbor")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_string();
            match id.as_str() {
                "show" => show_window(app),
                "refresh" => {
                    let _ = app.emit("docker://refresh", ());
                }
                "settings" => {
                    log_event("INFO", "Einstellungen aus der Menüleiste angefordert");
                    PENDING_SETTINGS.store(true, Ordering::SeqCst);
                    show_window(app);
                    let _ = app.emit("docker://open-settings", ());
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        let _ = handle.emit("docker://open-settings", ());
                    });
                }
                "quit" => {
                    log_event("INFO", "App beendet");
                    stop_tunnel();
                    app.exit(0);
                }
                _ => {
                    if let Some(rest) = id.strip_prefix("ctr:") {
                        if let Some((action, cid)) = rest.split_once(':') {
                            match action {
                                "logs" => {
                                    show_window(app);
                                    let _ = app.emit("docker://show-logs", cid.to_string());
                                }
                                "start" | "stop" | "restart" => {
                                    let app = app.clone();
                                    let action = action.to_string();
                                    let cid = cid.to_string();
                                    tauri::async_runtime::spawn(async move {
                                        if let Ok(docker) = client().await {
                                            let _ = match action.as_str() {
                                                "start" => docker
                                                    .start_container(&cid, None)
                                                    .await
                                                    .map(|_| ()),
                                                "restart" => docker
                                                    .restart_container(&cid, None)
                                                    .await
                                                    .map(|_| ()),
                                                _ => docker
                                                    .stop_container(
                                                        &cid,
                                                        Some(
                                                            StopContainerOptionsBuilder::default()
                                                                .build(),
                                                        ),
                                                    )
                                                    .await
                                                    .map(|_| ()),
                                            };
                                        }
                                        let _ = app.emit("docker://refresh", ());
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        })
        .build(app)?;
    Ok(())
}

async fn snapshot() -> Result<(DockerStatus, Vec<ContainerDto>), String> {
    let docker = client().await?;
    let settings = load_settings();
    let version = docker.version().await.map_err(|e| log_err("snapshot", e))?;
    let info = docker.info().await.map_err(|e| log_err("snapshot", e))?;
    let status = DockerStatus {
        version: version.version.unwrap_or_default(),
        api_version: version.api_version.unwrap_or_default(),
        os: version.os.unwrap_or_default(),
        running: info.containers_running.unwrap_or(0),
        paused: info.containers_paused.unwrap_or(0),
        stopped: info.containers_stopped.unwrap_or(0),
        images: info.images.unwrap_or(0),
        cpu: info.ncpu.unwrap_or(0) as i64,
        mem_total: info.mem_total.unwrap_or(0),
        host: if settings.use_ssh {
            format!("ssh://{}{}", settings.ssh_host, settings.ssh_socket)
        } else {
            settings.host.clone()
        },
    };
    let options = ListContainersOptionsBuilder::default()
        .all(settings.show_stopped)
        .build();
    let containers: Vec<ContainerDto> = docker
        .list_containers(Some(options))
        .await
        .map_err(|e| log_err("snapshot", e))?
        .into_iter()
        .map(to_dto)
        .collect();
    Ok((status, containers))
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            setup_tray(&handle)?;
            let startup_settings = load_settings();
            apply_dock_mode(&handle, &dock_mode(&startup_settings));
            log_event(
                "INFO",
                format!(
                    "App gestartet (Version {}) – {}",
                    env!("CARGO_PKG_VERSION"),
                    describe_settings(&startup_settings)
                ),
            );
            refresh_tray(&handle, None, None, Some("Verbinde mit Docker…"));

            tauri::async_runtime::spawn(async move {
                loop {
                    match snapshot().await {
                        Ok((status, containers)) => {
                            refresh_tray(&handle, Some(&status), Some(&containers), None)
                        }
                        Err(e) => {
                            log_event("ERROR", format!("Status-Abfrage: {}", e));
                            refresh_tray(&handle, None, None, Some(&short_error(&e)))
                        }
                    }
                    let settings = load_settings();
                    tokio::time::sleep(Duration::from_secs(settings.refresh_secs.max(2))).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                let app = window.app_handle();
                if dock_mode(&load_settings()) == "window" {
                    apply_dock_policy(app, false);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            take_pending_settings,
            read_compose_file,
            list_compose_projects,
            default_compose_dir,
            create_compose_file,
            write_compose_file,
            apply_compose_project,
            log_location,
            read_log,
            clear_log,
            open_log_folder,
            save_settings,
            docker_status,
            check_docker_update,
            check_app_update,
            install_app_update,
            update_docker,
            detect_docker_socket,
            list_containers,
            container_action,
            container_state,
            container_logs,
            container_inspect,
            container_stats,
            list_images,
            remove_image,
            prune_images,
            pull_image,
            pull_outdated_images,
            check_image_updates,
            list_networks,
            create_network,
            remove_network,
            connect_network,
            disconnect_network
        ])
        .build(tauri::generate_context!())
        .expect("Fehler beim Start der Anwendung")
        .run(|_app, event| {
            if matches!(
                event,
                tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }
            ) {
                stop_tunnel();
            }
        });
}
