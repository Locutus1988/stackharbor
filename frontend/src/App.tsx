import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface Settings {
  host: string;
  tls: boolean;
  ca_cert: string | null;
  client_cert: string | null;
  client_key: string | null;
  refresh_secs: number;
  tray_title: boolean;
  show_stopped: boolean;
  use_ssh: boolean;
  ssh_host: string;
  ssh_port: number;
  ssh_socket: string;
  ssh_key: string;
  stop_timeout: number;
  dock_mode: string;
}

interface Port {
  public: number | null;
  private: number;
  typ: string;
}

interface Container {
  id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  created: number;
  ports: Port[];
  health: string | null;
  compose_project: string | null;
  compose_files: string[];
  compose_dir: string | null;
  networks: string[];
}

interface Image {
  id: string;
  tags: string[];
  size: number;
  created: number;
  containers: number;
}

interface ProjectContainer {
  id: string;
  name: string;
  state: string;
}

interface ComposeProject {
  name: string;
  working_dir: string | null;
  files: string[];
  containers: ProjectContainer[];
}

interface DetectedSocket {
  socket: string;
  origin: string;
}

interface AppUpdateInfo {
  current: string;
  latest: string;
  url: string;
  update_available: boolean;
  brew: boolean;
}

interface DockerUpdateInfo {
  current: string;
  available: string;
  update_available: boolean;
  can_update: boolean;
  hint: string;
}

interface UpdateInfo {
  id: string;
  tag: string;
  current: string | null;
  remote: string | null;
  update: boolean;
  error: string | null;
}

interface Network {
  id: string;
  name: string;
  driver: string;
  scope: string;
  internal: boolean;
  containers: number;
}

interface Status {
  version: string;
  api_version: string;
  os: string;
  running: number;
  paused: number;
  stopped: number;
  images: number;
  cpu: number;
  mem_total: number;
  host: string;
}

interface Stats {
  cpu_percent: number;
  mem_usage: number;
  mem_limit: number;
  mem_percent: number;
  net_rx: number;
  net_tx: number;
  pids: number;
}

type Tab = "containers" | "images" | "networks" | "compose" | "system" | "logs";
type DetailTab = "logs" | "stats" | "inspect" | "compose";

const EMPTY_SETTINGS: Settings = {
  host: "unix:///var/run/docker.sock",
  tls: false,
  ca_cert: "",
  client_cert: "",
  client_key: "",
  refresh_secs: 10,
  tray_title: true,
  show_stopped: true,
  use_ssh: false,
  ssh_host: "",
  ssh_port: 22,
  ssh_socket: "/var/run/docker.sock",
  ssh_key: "",
  stop_timeout: 10,
  dock_mode: "window",
};

function bytes(value: number) {
  if (!value) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let v = value;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v.toFixed(v >= 10 || i === 0 ? 0 : 1)} ${units[i]}`;
}

function relative(unix: number) {
  if (!unix) return "–";
  const diff = Date.now() / 1000 - unix;
  if (diff < 60) return "gerade eben";
  if (diff < 3600) return `vor ${Math.floor(diff / 60)} Min.`;
  if (diff < 86400) return `vor ${Math.floor(diff / 3600)} Std.`;
  const days = Math.floor(diff / 86400);
  if (days < 30) return `vor ${days} Tg.`;
  return new Date(unix * 1000).toLocaleDateString("de-DE");
}

function statePill(state: string) {
  const map: Record<string, { label: string; cls: string }> = {
    running: { label: "läuft", cls: "green" },
    exited: { label: "gestoppt", cls: "red" },
    paused: { label: "pausiert", cls: "amber" },
    created: { label: "angelegt", cls: "" },
    restarting: { label: "startet neu", cls: "amber" },
    dead: { label: "dead", cls: "red" },
  };
  const info = map[state] || { label: state, cls: "" };
  return (
    <span className={`pill ${info.cls}`}>
      <span className="dot" style={{ background: info.cls === "green" ? "var(--green)" : info.cls === "red" ? "var(--red)" : info.cls === "amber" ? "var(--amber)" : "var(--muted)" }} />
      {info.label}
    </span>
  );
}

type ImageState = { label: string; cls: string; title?: string };

function imageStatus(img: Image, updates: Record<string, UpdateInfo>): ImageState {
  if (!img.tags[0]) {
    return { label: "ohne Tag", cls: "" };
  }
  const info = updates[img.tags[0]];
  if (!info) {
    return { label: "ungeprüft", cls: "", title: "Noch nicht gegen die Registry geprüft" };
  }
  if (info.error) {
    return { label: "nicht prüfbar", cls: "red", title: info.error };
  }
  if (info.update) {
    return { label: "Update verfügbar", cls: "amber", title: "Registry-Digest weicht vom lokalen Image ab" };
  }
  return { label: "aktuell", cls: "green", title: "Lokales Image entspricht der Registry" };
}

function ImageStatusPill({
  img,
  updates,
}: {
  img: Image;
  updates: Record<string, UpdateInfo>;
}) {
  const state = imageStatus(img, updates);
  const color =
    state.cls === "green"
      ? "var(--green)"
      : state.cls === "amber"
      ? "var(--amber)"
      : state.cls === "red"
      ? "var(--red)"
      : "var(--muted)";
  return (
    <span className={"pill " + state.cls} title={state.title}>
      <span className="dot" style={{ background: color }} />
      {state.label}
    </span>
  );
}

export default function App() {
  const [settings, setSettings] = useState<Settings>(EMPTY_SETTINGS);
  const [draft, setDraft] = useState<Settings>(EMPTY_SETTINGS);
  const [status, setStatus] = useState<Status | null>(null);
  const [containers, setContainers] = useState<Container[]>([]);
  const [images, setImages] = useState<Image[]>([]);
  const [networks, setNetworks] = useState<Network[]>([]);
  const [tab, setTab] = useState<Tab>("containers");
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [selected, setSelected] = useState<Container | null>(null);
  const [detailTab, setDetailTab] = useState<DetailTab>("logs");
  const [logs, setLogs] = useState("");
  const [stats, setStats] = useState<Stats | null>(null);
  const [inspect, setInspect] = useState("");
  const [toast, setToast] = useState("");
  const [busy, setBusy] = useState("");
  const [pullName, setPullName] = useState("nginx:latest");
  const [pullStatus, setPullStatus] = useState("");
  const [updates, setUpdates] = useState<Record<string, UpdateInfo>>({});
  const [checking, setChecking] = useState(false);
  const [logText, setLogText] = useState("");
  const [detecting, setDetecting] = useState(false);
  const [composePath, setComposePath] = useState("");
  const [composeText, setComposeText] = useState("");
  const [composeOriginal, setComposeOriginal] = useState("");
  const [savingCompose, setSavingCompose] = useState(false);
  const [composeError, setComposeError] = useState("");
  const [applyingCompose, setApplyingCompose] = useState(false);
  const [composeOutput, setComposeOutput] = useState("");
  const [envRaw, setEnvRaw] = useState(false);
  const [envShowAll, setEnvShowAll] = useState(false);
  const [envRevealed, setEnvRevealed] = useState<Record<string, boolean>>({});
  const [dockerUpdate, setDockerUpdate] = useState<DockerUpdateInfo | null>(null);
  const [updatingDocker, setUpdatingDocker] = useState(false);
  const [checkingDocker, setCheckingDocker] = useState(false);
  const [dockerCheckedAt, setDockerCheckedAt] = useState("");
  const [appUpdate, setAppUpdate] = useState<AppUpdateInfo | null>(null);
  const [checkingApp, setCheckingApp] = useState(false);
  const [installingApp, setInstallingApp] = useState(false);
  const [updateOutput, setUpdateOutput] = useState("");
  const [sudoPassword, setSudoPassword] = useState("");
  const [newNetwork, setNewNetwork] = useState<
    { name: string; driver: string; internal: boolean; subnet: string } | null
  >(null);
  const [networkMembers, setNetworkMembers] = useState<Network | null>(null);
  const [networkBusy, setNetworkBusy] = useState("");
  const [projects, setProjects] = useState<ComposeProject[]>([]);
  const [activeProject, setActiveProject] = useState("");
  const [newProject, setNewProject] = useState<
    { name: string; dir: string; content: string } | null
  >(null);
  const [creating, setCreating] = useState(false);
  const [confirmState, setConfirmState] = useState<
    { title: string; body: string; label: string; action: () => void } | null
  >(null);
  const updateCheckDone = useRef(false);
  const [updatingAll, setUpdatingAll] = useState(false);
  const [logPath, setLogPath] = useState("");
  const [loading, setLoading] = useState(true);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const notify = useCallback((message: string) => {
    setToast(message);
    window.setTimeout(() => setToast(""), 3200);
  }, []);

  const load = useCallback(async () => {
    try {
      const [st, cs] = await Promise.all([
        invoke<Status>("docker_status"),
        invoke<Container[]>("list_containers"),
      ]);
      setStatus(st);
      setContainers(cs);
      setError("");
      setLoading(false);
      return true;
    } catch (e) {
      setError(String(e));
      setStatus(null);
      setContainers([]);
      setLoading(false);
      return false;
    }
  }, []);

  const loadImages = useCallback(async () => {
    try {
      setImages(await invoke<Image[]>("list_images"));
      setError("");
    } catch (e) {
      setError(String(e));
    }
  }, []);

  const loadNetworks = useCallback(async () => {
    try {
      setNetworks(await invoke<Network[]>("list_networks"));
      setError("");
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    (async () => {
      try {
        const cfg = await invoke<Settings>("get_settings");
        const normalized = { ...EMPTY_SETTINGS, ...cfg };
        setSettings(normalized);
        setDraft(normalized);
      } catch {
        /* defaults */
      }
      const ok = await load();
      if (ok) {
        loadImages();
        loadNetworks();
      }
    })();
  }, [load, loadImages, loadNetworks]);

  useEffect(() => {
    const unlistenRefresh = listen("docker://refresh", () => {
      load();
    });
    const unlistenSettings = listen("docker://open-settings", () => {
      setDraft(settingsRef.current);
      setSettingsOpen(true);
    });
    const unlistenChecked = listen<UpdateInfo>("update://checked", (event) => {
      setUpdates((prev) => ({ ...prev, [event.payload.tag]: event.payload }));
    });
    const unlistenLogs = listen<string>("docker://show-logs", async (event) => {
      try {
        const list = await invoke<Container[]>("list_containers");
        const target = list.find((c) => c.id === event.payload);
        if (target) {
          setSelected(target);
          setDetailTab("logs");
        }
      } catch {
        /* ignore */
      }
    });
    const unlistenPull = listen<{ name: string; status: string }>("pull://progress", (event) => {
      setPullStatus(`${event.payload.name} · ${event.payload.status}`);
    });
    const checkPending = () => {
      invoke<boolean>("take_pending_settings")
        .then((pending) => {
          if (pending) {
            setDraft(settingsRef.current);
            setSettingsOpen(true);
          }
        })
        .catch(() => undefined);
    };

    checkPending();
    window.addEventListener("focus", checkPending);
    const pendingTimer = window.setInterval(checkPending, 1500);

    return () => {
      window.clearInterval(pendingTimer);
      window.removeEventListener("focus", checkPending);
      unlistenRefresh.then((u) => u());
      unlistenSettings.then((u) => u());
      unlistenPull.then((u) => u());
      unlistenLogs.then((u) => u());
      unlistenChecked.then((u) => u());
    };
  }, [load]);

  useEffect(() => {
    if (!settings.refresh_secs) return;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      load();
      if (tab === "images") loadImages();
      if (tab === "networks") loadNetworks();
    }, Math.max(3, settings.refresh_secs) * 1000);
    return () => window.clearInterval(timer);
  }, [settings.refresh_secs, tab, load, loadImages, loadNetworks]);

  useEffect(() => {
    invoke<string>("log_location").then(setLogPath).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (tab !== "system") return;
    void checkDockerUpdate(true);
    void checkAppUpdate(true);
  }, [tab]);

  useEffect(() => {
    if (tab !== "compose") return;
    void loadProjects();
  }, [tab]);

  useEffect(() => {
    if (tab !== "logs") return;
    loadLog();
    const timer = window.setInterval(loadLog, 3000);
    return () => window.clearInterval(timer);
  }, [tab]);

  useEffect(() => {
    if (tab !== "images" || !status || updateCheckDone.current) return;
    updateCheckDone.current = true;
    checkUpdates(true);
  }, [tab, status]);

  useEffect(() => {
    if (!selected) return;
    if (detailTab === "logs") {
      const fetchLogs = () =>
        invoke<string>("container_logs", { id: selected.id, tail: 400 })
          .then(setLogs)
          .catch((e) => setLogs(String(e)));
      fetchLogs();
      const timer = window.setInterval(fetchLogs, 4000);
      return () => window.clearInterval(timer);
    }
    if (detailTab === "stats") {
      const fetchStats = () =>
        invoke<Stats>("container_stats", { id: selected.id })
          .then(setStats)
          .catch((e) => notify(String(e)));
      fetchStats();
      const timer = window.setInterval(fetchStats, 3000);
      return () => window.clearInterval(timer);
    }
    if (detailTab === "inspect") {
      invoke<string>("container_inspect", { id: selected.id })
        .then(setInspect)
        .catch((e) => setInspect(String(e)));
    }
    if (detailTab === "compose") {
      const files = selected.compose_files || [];
      setComposePath(files[0] || "");
      setComposeText("");
      if (files.length > 0) {
        loadCompose(files[0]);
      }
    }
  }, [selected, detailTab, notify]);

  function ask(title: string, body: string, label: string, action: () => void) {
    setConfirmState({ title, body, label, action });
  }

  async function openNewProject() {
    let dir = "";
    try {
      dir = await invoke<string>("default_compose_dir");
    } catch {
      /* leer lassen */
    }
    setNewProject({
      name: "",
      dir,
      content: [
        "services:",
        "  app:",
        "    image: nginx:latest",
        "    container_name: app",
        "    restart: unless-stopped",
        "    ports:",
        '      - "8080:80"',
        "",
      ].join(String.fromCharCode(10)),
    });
  }

  async function createProject() {
    if (!newProject) return;
    setCreating(true);
    try {
      const path = await invoke<string>("create_compose_file", {
        dir: newProject.dir,
        name: newProject.name,
        content: newProject.content,
      });
      notify("Projekt angelegt: " + path);
      setNewProject(null);
      await loadProjects();
    } catch (e) {
      notify(String(e));
    } finally {
      setCreating(false);
    }
  }

  async function createNetwork() {
    if (!newNetwork) return;
    setNetworkBusy("create");
    try {
      await invoke("create_network", {
        name: newNetwork.name,
        driver: newNetwork.driver,
        internal: newNetwork.internal,
        subnet: newNetwork.subnet,
      });
      notify("Netzwerk angelegt: " + newNetwork.name);
      setNewNetwork(null);
      await loadNetworks();
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setNetworkBusy("");
    }
  }

  function deleteNetwork(network: Network) {
    ask("Netzwerk löschen", network.name + " wirklich entfernen?", "Löschen", () => {
      void doDeleteNetwork(network);
    });
  }

  async function doDeleteNetwork(network: Network) {
    setNetworkBusy(network.id);
    try {
      await invoke("remove_network", { name: network.name });
      notify(network.name + " entfernt");
      await loadNetworks();
    } catch (e) {
      notify(String(e));
    } finally {
      setNetworkBusy("");
    }
  }

  async function openMembers(network: Network) {
    setNetworkMembers(network);
    try {
      await load();
    } catch {
      /* ignore */
    }
  }

  async function toggleMembership(network: Network, container: Container, connected: boolean) {
    setNetworkBusy(network.id + ":" + container.id);
    try {
      await invoke(connected ? "disconnect_network" : "connect_network", {
        network: network.name,
        container: container.id,
      });
      notify(container.name + (connected ? " getrennt" : " verbunden"));
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setNetworkBusy("");
    }
  }

  async function checkAppUpdate(silent = false) {
    setCheckingApp(true);
    try {
      const info = await invoke<AppUpdateInfo>("check_app_update");
      setAppUpdate(info);
      if (!silent && !info.update_available) {
        notify("Stackharbor ist aktuell (" + info.current + ")");
      }
    } catch (e) {
      if (!silent) notify(String(e));
    } finally {
      setCheckingApp(false);
    }
  }

  function runAppUpdate() {
    if (!appUpdate) return;
    ask(
      "Stackharbor aktualisieren",
      appUpdate.brew
        ? "Die App wird über Homebrew auf Version " + appUpdate.latest + " aktualisiert und danach neu gestartet."
        : "Das DMG für Version " + appUpdate.latest + " wird heruntergeladen und im Finder geöffnet.",
      "Aktualisieren",
      () => {
        void doAppUpdate();
      }
    );
  }

  async function doAppUpdate() {
    if (!appUpdate) return;
    setInstallingApp(true);
    try {
      const message = await invoke<string>("install_app_update", { latest: appUpdate.latest });
      notify(message);
    } catch (e) {
      notify(String(e));
    } finally {
      setInstallingApp(false);
    }
  }

  async function checkDockerUpdate(silent = false) {
    setCheckingDocker(true);
    try {
      const result = await invoke<DockerUpdateInfo>("check_docker_update");
      setDockerUpdate(result);
      setDockerCheckedAt(new Date().toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" }));
      if (!silent) {
        if (result.update_available) {
          notify("Docker " + result.available + " verfügbar, installiert ist " + result.current);
        } else if (result.available) {
          notify("Docker ist aktuell (" + result.current + ")");
        } else {
          notify("Keine Paketinformationen vom Server erhalten");
        }
      }
    } catch (e) {
      notify(String(e));
    } finally {
      setCheckingDocker(false);
    }
  }

  function runDockerUpdate() {
    ask(
      "Docker aktualisieren",
      "Die neuesten docker-ce-Pakete werden installiert und der Dienst neu gestartet. Laufende Container starten dabei neu.",
      "Aktualisieren",
      () => {
        void doDockerUpdate();
      }
    );
  }

  async function doDockerUpdate() {
    setUpdatingDocker(true);
    setUpdateOutput("");
    try {
      const output = await invoke<string>("update_docker", {
        password: sudoPassword || null,
      });
      setSudoPassword("");
      setUpdateOutput(output);
      notify("Docker aktualisiert");
      await checkDockerUpdate();
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setUpdatingDocker(false);
    }
  }

  async function loadProjects() {
    try {
      const list = await invoke<ComposeProject[]>("list_compose_projects");
      setProjects(list);
      if (list.length > 0 && !list.some((p) => p.name === activeProject)) {
        void selectProject(list[0]);
      }
    } catch (e) {
      notify(String(e));
    }
  }

  async function selectProject(project: ComposeProject) {
    setActiveProject(project.name);
    setComposePath(project.files[0] || "");
    setComposeText("");
    setComposeOriginal("");
    if (project.files[0]) {
      await loadCompose(project.files[0]);
    }
  }

  function envEntries(text: string) {
    return text.split(String.fromCharCode(10)).map((line, index) => {
      const match = line.match(/^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=(.*)$/);
      return { index, line, key: match ? match[1] : "", value: match ? match[2] : "" };
    });
  }

  async function loadCompose(path: string) {
    try {
      const file = await invoke<{ path: string; content: string }>("read_compose_file", { path });
      setComposePath(file.path);
      setComposeText(file.content);
      setComposeOriginal(file.content);
      setComposeError("");
      setEnvRaw(false);
      setEnvShowAll(false);
      setEnvRevealed({});
    } catch (e) {
      setComposeError(String(e));
      notify(String(e));
    }
  }

  function composeFileOf(projectName: string): string {
    const project = projects.find((p) => p.name === projectName);
    if (project) {
      const compose = project.files.find((file) => {
        const name = file.split("/").pop() || "";
        return (
          name.startsWith("docker-compose") ||
          name.endsWith(".yml") ||
          name.endsWith(".yaml")
        );
      });
      if (compose) return compose;
    }
    return composePath;
  }

  function applyCompose() {
    if (!composePath) return;
    ask(
      "Compose anwenden",
      "Im Projektordner wird docker compose up -d ausgeführt. Geänderte Dienste werden neu erstellt, laufende Container kurz ersetzt.",
      "Anwenden",
      () => {
        void doApplyCompose();
      }
    );
  }

  async function doApplyCompose() {
    setApplyingCompose(true);
    setComposeOutput("");
    try {
      const output = await invoke<string>("apply_compose_project", {
        file: composeFileOf(activeProject),
        project: activeProject,
      });
      setComposeOutput(output || "Fertig.");
      notify("Compose angewendet");
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setApplyingCompose(false);
    }
  }

  async function saveCompose() {
    if (!composePath) return;
    ask(
      "Compose-Datei speichern",
      "Die Datei wird auf dem Server überschrieben. Vorher legt die App eine Sicherungskopie an.",
      "Speichern",
      () => {
        void writeCompose();
      }
    );
  }

  async function writeCompose() {
    setSavingCompose(true);
    try {
      const backup = await invoke<string>("write_compose_file", {
        path: composePath,
        content: composeText,
      });
      setComposeOriginal(composeText);
      notify("Gespeichert, Sicherung: " + backup.split("/").pop());
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setSavingCompose(false);
    }
  }
  useEffect(() => {
    if (!envRaw || !composePath.toLowerCase().endsWith(".env")) return;
    const timer = window.setTimeout(() => {
      setEnvRaw(false);
      notify("Klartext nach 5 Minuten automatisch ausgeblendet");
    }, 5 * 60 * 1000);
    return () => window.clearTimeout(timer);
  }, [envRaw, composePath, notify]);

  const visibleContainers = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return containers;
    return containers.filter(
      (c) =>
        c.name.toLowerCase().includes(q) ||
        c.image.toLowerCase().includes(q) ||
        (c.compose_project || "").toLowerCase().includes(q) ||
        c.state.toLowerCase().includes(q)
    );
  }, [containers, query]);

  const visibleImages = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return images;
    return images.filter((i) => i.tags.join(" ").toLowerCase().includes(q) || i.id.includes(q));
  }, [images, query]);

  const outdatedCount = useMemo(
    () => Object.values(updates).filter((u) => u.update).length,
    [updates]
  );

  const visibleNetworks = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return networks;
    return networks.filter((n) => n.name.toLowerCase().includes(q) || n.driver.includes(q));
  }, [networks, query]);

  async function waitForState(id: string, target: string) {
    for (let attempt = 0; attempt < 30; attempt += 1) {
      try {
        const state = await invoke<string>("container_state", { id });
        if (state) {
          setContainers((prev) =>
            prev.map((c) => (c.id === id && c.state !== state ? { ...c, state } : c))
          );
          if (state === target) return;
        }
      } catch {
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 350));
    }
  }

  async function act(container: Container, action: string) {
    const optimistic =
      action === "start" || action === "unpause" || action === "restart"
        ? "running"
        : action === "stop"
        ? "exited"
        : action === "pause"
        ? "paused"
        : null;

    if (optimistic) {
      setContainers((prev) =>
        prev.map((c) =>
          c.id === container.id
            ? {
                ...c,
                state: optimistic,
                status:
                  action === "stop"
                    ? "wird gestoppt…"
                    : action === "restart"
                    ? "startet neu…"
                    : "wird gestartet…",
              }
            : c
        )
      );
    }

    setBusy(container.id + ":" + action);
    try {
      await invoke("container_action", { id: container.id, action });
      notify(
        container.name +
          ": " +
          ({ start: "gestartet", stop: "gestoppt", restart: "neu gestartet", pause: "pausiert", unpause: "fortgesetzt", remove: "entfernt" }[action] || action)
      );
      if (action === "remove") {
        setSelected(null);
        await load();
        return;
      }
      if (optimistic) {
        await waitForState(container.id, optimistic);
      }
      void load();
    } catch (e) {
      notify(String(e));
      await load();
    } finally {
      setBusy("");
    }
  }

  async function saveSettings() {
    try {
      const payload: Settings = {
        ...draft,
        ca_cert: draft.ca_cert || null,
        client_cert: draft.client_cert || null,
        client_key: draft.client_key || null,
      };
      await invoke("save_settings", { settings: payload });
      setSettings(payload);
      setSettingsOpen(false);
      notify("Einstellungen gespeichert");
      const ok = await load();
      if (ok) {
        loadImages();
        loadNetworks();
      }
    } catch (e) {
      notify(String(e));
    }
  }

  async function testConnection() {
    setBusy("test");
    try {
      await invoke("save_settings", { settings: draft });
      const st = await invoke<Status>("docker_status");
      notify(`Verbunden mit Docker ${st.version} (API ${st.api_version})`);
      setSettings(draft);
      await load();
    } catch (e) {
      notify(String(e));
    } finally {
      setBusy("");
    }
  }

  async function loadLog() {
    try {
      setLogText(await invoke<string>("read_log", { tail: 400 }));
    } catch (e) {
      setLogText(String(e));
    }
  }

  async function clearLog() {
    ask("Protokoll leeren", "Alle bisherigen Einträge werden entfernt.", "Leeren", () => {
      void doClearLog();
    });
  }

  async function doClearLog() {
    try {
      await invoke("clear_log");
      await loadLog();
      notify("Protokoll geleert");
    } catch (e) {
      notify(String(e));
    }
  }
  async function openLogFolder() {
    try {
      await invoke<string>("open_log_folder");
    } catch (e) {
      notify(String(e));
    }
  }

  async function updateAll() {
    setUpdatingAll(true);
    setPullStatus("Suche veraltete Images…");
    try {
      const result = await invoke<string>("pull_outdated_images");
      notify(result);
      setUpdates((prev) => {
        const next: Record<string, UpdateInfo> = {};
        Object.entries(prev).forEach(([tag, info]) => {
          next[tag] = { ...info, update: false };
        });
        return next;
      });
      await loadImages();
      await checkUpdates(true);
    } catch (e) {
      notify(String(e));
    } finally {
      setUpdatingAll(false);
      setPullStatus("");
    }
  }

  async function detectSocket() {
    setDetecting(true);
    try {
      const result = await invoke<DetectedSocket>("detect_docker_socket", {
        useSsh: draft.use_ssh,
        sshHost: draft.ssh_host,
        sshPort: draft.ssh_port,
        sshKey: draft.ssh_key || null,
      });
      if (draft.use_ssh) {
        setDraft({ ...draft, ssh_socket: result.socket });
      } else {
        setDraft({ ...draft, host: "unix://" + result.socket });
      }
      notify("Socket gefunden: " + result.socket + " (" + result.origin + ")");
    } catch (e) {
      notify(String(e));
    } finally {
      setDetecting(false);
    }
  }

  async function checkUpdates(silent = false) {
    setChecking(true);
    setUpdates({});
    try {
      const list = await invoke<UpdateInfo[]>("check_image_updates");
      const map: Record<string, UpdateInfo> = {};
      list.forEach((item) => {
        map[item.tag] = item;
      });
      setUpdates(map);
      const available = list.filter((item) => item.update).length;
      const failed = list.filter((item) => item.error).length;
      if (silent) {
        return;
      }
      if (available > 0) {
        notify(available + (available === 1 ? " Image hat ein Update" : " Images haben Updates"));
      } else if (failed > 0) {
        notify("Prüfung nicht möglich: " + (list.find((i) => i.error)?.error || "Registry nicht erreichbar"));
      } else {
        notify("Alle Images sind aktuell");
      }
    } catch (e) {
      notify(String(e));
    } finally {
      setChecking(false);
    }
  }

  async function pull() {
    if (!pullName.trim()) return;
    setBusy("pull");
    setPullStatus(`${pullName} · starte…`);
    try {
      const result = await invoke<string>("pull_image", { name: pullName.trim() });
      notify(result);
      setUpdates({});
      await loadImages();
      await checkUpdates(true);
    } catch (e) {
      notify(String(e));
    } finally {
      setBusy("");
      setPullStatus("");
    }
  }

  async function removeImage(image: Image) {
    const label = image.tags[0] || image.id.slice(7, 19);
    ask("Image löschen", "Soll " + label + " gelöscht werden?", "Löschen", () => {
      void doRemoveImage(image, label);
    });
  }

  async function doRemoveImage(image: Image, label: string) {
    try {
      await invoke("remove_image", { id: image.id });
      notify(label + " gelöscht");
      await loadImages();
    } catch (e) {
      notify(String(e));
    }
  }
  async function prune() {
    ask("Aufräumen", "Alle ungenutzten Images werden entfernt.", "Aufräumen", () => {
      void doPrune();
    });
  }

  async function doPrune() {
    try {
      notify(await invoke<string>("prune_images"));
      await loadImages();
    } catch (e) {
      notify(String(e));
    }
  }
  const connected = !!status;

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <div className="logo">🐳</div>
          <div>
            <h1>Stackharbor</h1>
            <p className="mono">
              {settings.use_ssh ? "ssh://" + settings.ssh_host + settings.ssh_socket : status?.host || settings.host}
            </p>
          </div>
        </div>

        <div className="chips">
          <span className="chip">
            <span className={`dot ${connected ? "green" : "red"}`} />
            {connected ? `Docker ${status.version}` : "nicht verbunden"}
          </span>
          {connected && (
            <>
              <span className="chip">
                <b>{status.running}</b> laufend
              </span>
              <span className="chip">
                <b>{status.stopped}</b> gestoppt
              </span>
              <span className="chip">
                <b>{status.images}</b> Images
              </span>
            </>
          )}
        </div>

        <div className="top-actions">
          <button className="btn" onClick={() => { load(); loadImages(); loadNetworks(); }}>
            ⟳ Aktualisieren
          </button>
          <button className="btn" onClick={() => { setDraft(settings); setSettingsOpen(true); }}>
            ⚙︎ Einstellungen
          </button>
        </div>
      </header>

      <div className="layout">
        <nav className="sidebar">
          <button className={`nav-item ${tab === "containers" ? "active" : ""}`} onClick={() => setTab("containers")}>
            <span>▣</span> Container <span className="count">{containers.length}</span>
          </button>
          <button className={`nav-item ${tab === "images" ? "active" : ""}`} onClick={() => { setTab("images"); if (!images.length) loadImages(); }}>
            <span>◈</span> Images <span className="count">{images.length}</span>
          </button>
          <button className={`nav-item ${tab === "networks" ? "active" : ""}`} onClick={() => { setTab("networks"); if (!networks.length) loadNetworks(); }}>
            <span>⇄</span> Netzwerke <span className="count">{networks.length}</span>
          </button>
          <button className={`nav-item ${tab === "compose" ? "active" : ""}`} onClick={() => setTab("compose")}>
            <span>≡</span> Compose <span className="count">{projects.length}</span>
          </button>
          <button className={`nav-item ${tab === "system" ? "active" : ""}`} onClick={() => setTab("system")}>
            <span>ⓘ</span> System
          </button>

          <button className={`nav-item ${tab === "logs" ? "active" : ""}`} onClick={() => setTab("logs")}>
            <span>≡</span> Protokoll
          </button>

          <div className="sidebar-footer">
            Schließen blendet das Fenster aus. Das Symbol in der Menüleiste bleibt aktiv.
          </div>
        </nav>

        <main className="content">
          {error && (
            <div className="banner">
              <span>⚠︎</span>
              <div>
                <div style={{ fontWeight: 600, marginBottom: 3 }}>Keine Verbindung zum Docker-Daemon</div>
                <code>{error}</code>
              </div>
            </div>
          )}

          {loading && <div className="empty">Lade Docker-Daten…</div>}

          {!loading && tab === "containers" && (
            <>
              <div className="section-head">
                <h2>Container</h2>
                <div className="spacer" />
                <input
                  className="search"
                  placeholder="Suchen (Name, Image, Projekt)…"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
              </div>
              <div className="card">
                {visibleContainers.length === 0 ? (
                  <div className="empty">
                    <h3>Keine Container gefunden</h3>
                    <p>{error ? "Sobald Docker erreichbar ist, erscheinen deine Container hier." : "Es läuft gerade nichts."}</p>
                    <button className="btn primary" onClick={() => { setDraft(settings); setSettingsOpen(true); }}>
                      Verbindung einrichten
                    </button>
                  </div>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Name</th>
                        <th>Image</th>
                        <th>Status</th>
                        <th>Ports</th>
                        <th style={{ textAlign: "right" }}>Aktionen</th>
                      </tr>
                    </thead>
                    <tbody>
                      {visibleContainers.map((c) => (
                        <tr key={c.id} className={selected?.id === c.id ? "selected" : ""} onClick={() => { setSelected(c); setDetailTab("logs"); }}>
                          <td>
                            <div className="cell-name">
                              <div>
                                <div className="name">{c.name}</div>
                                <div className="sub">
                                  {c.compose_project ? `Projekt: ${c.compose_project}` : c.id.slice(0, 12)}
                                </div>
                              </div>
                            </div>
                          </td>
                          <td className="mono">{c.image}</td>
                          <td>
                            {statePill(c.state)}
                            {c.health && <div className="sub" style={{ marginTop: 4 }}>{c.health}</div>}
                          </td>
                          <td className="mono">
                            {c.ports.length === 0
                              ? "–"
                              : c.ports
                                  .slice(0, 3)
                                  .map((p) => (p.public ? `${p.public}→${p.private}` : `${p.private}`))
                                  .join(", ")}
                          </td>
                          <td onClick={(e) => e.stopPropagation()}>
                            <div className="row-actions">
                              {c.state === "running" ? (
                                <>
                                  <button className="btn tiny" disabled={busy === `${c.id}:stop`} onClick={() => act(c, "stop")}>Stop</button>
                                  <button className="btn tiny" disabled={busy === `${c.id}:restart`} onClick={() => act(c, "restart")}>Restart</button>
                                </>
                              ) : (
                                <button className="btn tiny primary" disabled={busy === `${c.id}:start`} onClick={() => act(c, "start")}>Start</button>
                              )}
                              <button className="btn tiny" onClick={async () => { setSelected(c); setDetailTab("logs"); }}>
                                Logs
                              </button>
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </>
          )}

          {!loading && tab === "images" && (
            <>
              <div className="section-head">
                <h2>Images</h2>
                {Object.keys(updates).length > 0 && (
                  <span className="chip">
                    <span
                      className={
                        "dot " + (Object.values(updates).some((u) => u.update) ? "amber" : "green")
                      }
                    />
                    {Object.values(updates).filter((u) => !u.update && !u.error).length} aktuell
                    {Object.values(updates).filter((u) => u.update).length > 0
                      ? " · " + Object.values(updates).filter((u) => u.update).length + " Update"
                      : ""}
                  </span>
                )}
                <div className="spacer" />
                <input className="search" placeholder="Image suchen…" value={query} onChange={(e) => setQuery(e.target.value)} />
              </div>
              <div className="pull-row">
                <input
                  placeholder="Image pullen oder aktualisieren, z. B. nginx:latest"
                  value={pullName}
                  onChange={(e) => setPullName(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && pull()}
                />
                <button className="btn primary" disabled={busy === "pull"} onClick={pull}>
                  {busy === "pull" ? "Lade…" : "Pull / Update"}
                </button>
                <button
                  className="btn primary"
                  disabled={checking || updatingAll || busy === "pull" || outdatedCount === 0}
                  onClick={updateAll}
                >
                  {updatingAll
                    ? "Aktualisiere…"
                    : "Alle updaten" + (outdatedCount > 0 ? " (" + outdatedCount + ")" : "")}
                </button>
                <button className="btn" disabled={checking || updatingAll} onClick={() => checkUpdates()}>
                  {checking ? "Prüfe…" : "Auf Updates prüfen"}
                </button>
                <button className="btn" onClick={prune}>Aufräumen</button>
              </div>
              {pullStatus && <div className="banner info small">{pullStatus}</div>}
              <div className="card">
                {visibleImages.length === 0 ? (
                  <div className="empty">
                    <h3>Keine Images</h3>
                    <p>Ziehe ein Image über das Feld oben.</p>
                  </div>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Repository / Tag</th>
                        <th>Status</th>
                        <th>Größe</th>
                        <th>Erstellt</th>
                        <th>Container</th>
                        <th style={{ textAlign: "right" }}>Aktionen</th>
                      </tr>
                    </thead>
                    <tbody>
                      {visibleImages.map((img) => (
                        <tr key={img.id}>
                          <td>
                            <div className="name">{img.tags[0] || img.tags.join(", ") || "<none>"}</div>
                            <div className="sub mono">{img.id.replace("sha256:", "").slice(0, 12)}</div>
                          </td>
                          <td>
                            <ImageStatusPill img={img} updates={updates} />
                          </td>
                          <td>{bytes(img.size)}</td>
                          <td className="muted">{relative(img.created)}</td>
                          <td>{img.containers || "–"}</td>
                          <td>
                            <div className="row-actions">
                              {img.tags[0] && (
                                <button className="btn tiny" disabled={busy === "pull"} onClick={async () => {
                                  setPullName(img.tags[0]);
                                  setBusy("pull");
                                  setPullStatus(`${img.tags[0]} · aktualisiere…`);
                                  try {
                                    notify(await invoke<string>("pull_image", { name: img.tags[0] }));
                                    setUpdates((prev) => {
                                      const entry = prev[img.tags[0]];
                                      return entry ? { ...prev, [img.tags[0]]: { ...entry, update: false } } : prev;
                                    });
                                    await loadImages();
                                  } catch (e) { notify(String(e)); }
                                  finally { setBusy(""); setPullStatus(""); }
                                }}>
                                  Update
                                </button>
                              )}
                              <button className="btn tiny danger" onClick={() => removeImage(img)}>Löschen</button>
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </>
          )}

          {!loading && tab === "networks" && (
            <>
              <div className="section-head">
                <h2>Netzwerke</h2>
                <div className="spacer" />
                <input className="search" placeholder="Netzwerk suchen…" value={query} onChange={(e) => setQuery(e.target.value)} />
                <button
                  className="btn primary"
                  onClick={() => setNewNetwork({ name: "", driver: "bridge", internal: false, subnet: "" })}
                >
                  + Neues Netzwerk
                </button>
              </div>
              <div className="card">
                {visibleNetworks.length === 0 ? (
                  <div className="empty">
                    <h3>Keine Netzwerke</h3>
                    <p>Der Daemon meldet keine Netzwerke.</p>
                  </div>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Name</th>
                        <th>Treiber</th>
                        <th>Scope</th>
                        <th>Container</th>
                        <th>Intern</th>
                        <th style={{ textAlign: "right" }}>Aktionen</th>
                      </tr>
                    </thead>
                    <tbody>
                      {visibleNetworks.map((n) => (
                        <tr key={n.id}>
                          <td>
                            <div className="name">{n.name}</div>
                            <div className="sub mono">{n.id.slice(0, 12)}</div>
                          </td>
                          <td>{n.driver}</td>
                          <td className="muted">{n.scope}</td>
                          <td>{n.containers}</td>
                          <td>{n.internal ? "ja" : "nein"}</td>
                          <td>
                            <div className="row-actions">
                              <button className="btn tiny" onClick={() => openMembers(n)}>Container</button>
                              <button
                                className="btn tiny danger"
                                disabled={["bridge", "host", "none"].includes(n.name) || networkBusy === n.id}
                                onClick={() => deleteNetwork(n)}
                              >
                                Löschen
                              </button>
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </>
          )}

          {!loading && tab === "system" && (
            <>
              <div className="section-head">
                <h2>System</h2>
              </div>

              <div className="card" style={{ padding: 18, marginBottom: 16 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
                  <div>
                    <div className="small muted" style={{ textTransform: "uppercase", letterSpacing: "0.04em" }}>
                      Stackharbor
                    </div>
                    <div style={{ fontSize: 18, fontWeight: 600, marginTop: 2 }}>
                      {appUpdate ? appUpdate.current : "–"}
                      {appUpdate && appUpdate.update_available && (
                        <span className="muted" style={{ fontWeight: 400 }}>{"  →  "}{appUpdate.latest}</span>
                      )}
                    </div>
                  </div>

                  <div style={{ marginLeft: "auto", display: "flex", gap: 8, alignItems: "center" }}>
                    {appUpdate && (
                      <span className={"pill " + (appUpdate.update_available ? "amber" : "green")}>
                        <span
                          className="dot"
                          style={{ background: appUpdate.update_available ? "var(--amber)" : "var(--green)" }}
                        />
                        {appUpdate.update_available ? "Update verfügbar" : "aktuell"}
                      </span>
                    )}
                    <button className="btn" disabled={checkingApp} onClick={() => checkAppUpdate()}>
                      {checkingApp ? "Prüfe…" : "Prüfen"}
                    </button>
                    <button
                      className="btn primary"
                      disabled={installingApp || !appUpdate || !appUpdate.update_available}
                      onClick={runAppUpdate}
                    >
                      {installingApp ? "Starte…" : "Aktualisieren"}
                    </button>
                  </div>
                </div>
                <p className="sub" style={{ margin: "10px 0 0" }}>
                  {appUpdate?.brew
                    ? "Installiert über Homebrew, der Knopf aktualisiert und startet die App neu."
                    : "Installiert über DMG, der Knopf lädt das neue DMG nach Downloads."}
                </p>
              </div>

              <div className="card" style={{ padding: 18, marginBottom: 16 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
                  <div>
                    <div className="label small muted" style={{ textTransform: "uppercase", letterSpacing: "0.04em" }}>
                      Docker Engine
                    </div>
                    <div style={{ fontSize: 18, fontWeight: 600, marginTop: 2 }}>
                      {dockerUpdate ? dockerUpdate.current || "–" : status?.version || "–"}
                      {dockerUpdate && dockerUpdate.available && dockerUpdate.update_available && (
                        <span className="muted" style={{ fontWeight: 400 }}>{"  →  "}{dockerUpdate.available}</span>
                      )}
                    </div>
                  </div>

                  <div style={{ marginLeft: "auto", display: "flex", gap: 8, alignItems: "center" }}>
                    {dockerUpdate && (
                      <span className={"pill " + (dockerUpdate.update_available ? "amber" : "green")}>
                        <span
                          className="dot"
                          style={{ background: dockerUpdate.update_available ? "var(--amber)" : "var(--green)" }}
                        />
                        {dockerUpdate.update_available ? "Update verfügbar" : "aktuell"}
                      </span>
                    )}
                    <button className="btn" disabled={checkingDocker} onClick={() => checkDockerUpdate()}>
                      {checkingDocker ? "Prüfe…" : "Prüfen"}
                    </button>
                    {dockerUpdate && dockerUpdate.update_available && !dockerUpdate.can_update && (
                      <input
                        type="password"
                        className="search"
                        style={{ width: 180 }}
                        placeholder="sudo-Passwort"
                        value={sudoPassword}
                        onChange={(e) => setSudoPassword(e.target.value)}
                      />
                    )}
                    <button
                      className="btn primary"
                      disabled={
                        updatingDocker ||
                        !dockerUpdate ||
                        !dockerUpdate.update_available ||
                        (!dockerUpdate.can_update && !sudoPassword)
                      }
                      onClick={runDockerUpdate}
                    >
                      {updatingDocker ? "Aktualisiere…" : "Docker aktualisieren"}
                    </button>
                  </div>
                </div>

                {dockerUpdate && (
                  <p className="sub" style={{ margin: "10px 0 0" }}>
                    {dockerUpdate.hint}
                    {dockerCheckedAt && " · zuletzt geprüft um " + dockerCheckedAt}
                  </p>
                )}
                {updateOutput && (
                  <pre className="logs" style={{ marginTop: 12, maxHeight: 220 }}>{updateOutput}</pre>
                )}
              </div>

              <div className="card" style={{ padding: 18 }}>
                {status ? (
                  <div className="stats-grid">
                    <div className="stat"><div className="label">Docker-Version</div><div className="value">{status.version}</div></div>
                    <div className="stat"><div className="label">API-Version</div><div className="value">{status.api_version}</div></div>
                    <div className="stat"><div className="label">Container laufend</div><div className="value">{status.running}</div></div>
                    <div className="stat"><div className="label">Container gestoppt</div><div className="value">{status.stopped}</div></div>
                    <div className="stat"><div className="label">Images</div><div className="value">{status.images}</div></div>
                    <div className="stat"><div className="label">CPUs</div><div className="value">{status.cpu}</div></div>
                    <div className="stat"><div className="label">Arbeitsspeicher</div><div className="value">{bytes(status.mem_total)}</div></div>
                    <div className="stat"><div className="label">Plattform</div><div className="value">{status.os || "–"}</div></div>
                    <div className="stat" style={{ gridColumn: "1 / -1" }}>
                      <div className="label">Verbindung</div>
                      <div className="value mono" style={{ fontSize: 13 }}>{status.host}</div>
                    </div>
                  </div>
                ) : (
                  <div className="empty"><h3>Keine Verbindung</h3><p>Prüfe Host und TLS-Einstellungen.</p></div>
                )}
              </div>
            </>
          )}
          {tab === "logs" && (
            <>
              <div className="section-head">
                <h2>Protokoll</h2>
                <div className="spacer" />
                <button className="btn" onClick={loadLog}>⟳ Aktualisieren</button>
                <button className="btn" onClick={openLogFolder}>Im Finder zeigen</button>
                <button className="btn danger" onClick={clearLog}>Leeren</button>
              </div>
              {logPath && <p className="sub mono" style={{ marginTop: -8, marginBottom: 12 }}>{logPath}</p>}
              <pre className="logs" style={{ minHeight: 320, maxHeight: "none" }}>{logText}</pre>
            </>
          )}

          {tab === "compose" && (
            <>
              <div className="section-head">
                <h2>Compose-Projekte</h2>
                <div className="spacer" />
                <button className="btn primary" onClick={openNewProject}>+ Neues Projekt</button>
                <button className="btn" onClick={loadProjects}>⟳ Aktualisieren</button>
              </div>

              {projects.length === 0 ? (
                <div className="card">
                  <div className="empty">
                    <h3>Keine Compose-Projekte gefunden</h3>
                    <p>Projekte erkennt die App an den Labels der Container.</p>
                  </div>
                </div>
              ) : (
                <div className="compose-layout">
                  <div className="card compose-list">
                    {projects.map((project) => (
                      <button
                        key={project.name}
                        className={"project" + (activeProject === project.name ? " active" : "")}
                        onClick={() => selectProject(project)}
                      >
                        <div className="name">{project.name}</div>
                        <div className="sub">
                          {project.containers.length} Container · {project.files.length} Datei
                          {project.files.length === 1 ? "" : "en"}
                        </div>
                      </button>
                    ))}
                  </div>

                  <div className="card compose-editor">
                    {!activeProject ? (
                      <div className="empty">Projekt auswählen</div>
                    ) : (
                      <>
                        <div style={{ display: "flex", alignItems: "center", gap: 10, marginBottom: 10 }}>
                          <h3 style={{ margin: 0, fontSize: 15 }}>{activeProject}</h3>
                          <div style={{ marginLeft: "auto", display: "flex", gap: 6, flexWrap: "wrap" }}>
                            {(projects.find((p) => p.name === activeProject)?.containers || []).map((c) => (
                              <span key={c.id} className={"pill " + (c.state === "running" ? "green" : "red")}>
                                {c.state === "running" ? "🟢" : "🔴"} {c.name}
                              </span>
                            ))}
                          </div>
                        </div>

                        {(projects.find((p) => p.name === activeProject)?.files.length || 0) > 1 && (
                          <div className="field">
                            <label>Datei</label>
                            <select
                              value={composePath}
                              onChange={(e) => loadCompose(e.target.value)}
                              style={{ width: "100%", padding: "7px 10px", borderRadius: 8, border: "1px solid var(--line)", background: "var(--panel-soft)", color: "var(--text)" }}
                            >
                              {(projects.find((p) => p.name === activeProject)?.files || []).map((file) => (
                                <option key={file} value={file}>{file}</option>
                              ))}
                            </select>
                          </div>
                        )}

                        <p className="sub mono" style={{ marginTop: 0, marginBottom: 8 }}>{composePath}</p>
                        {composeError && <div className="banner"><span>⚠︎</span><div>{composeError}</div></div>}

                        {composePath.toLowerCase().endsWith(".env") && !envRaw ? (
                          <div>
                            <div style={{ display: "flex", gap: 8, alignItems: "center", marginBottom: 10 }}>
                              <span className="sub">Werte sind ausgeblendet.</span>
                              <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
                                <button
                                  className="btn tiny"
                                  onClick={() => setEnvShowAll((prev) => !prev)}
                                >
                                  {envShowAll ? "Alle verbergen" : "Alle anzeigen"}
                                </button>
                                <button
                                  className="btn tiny"
                                  onClick={() =>
                                    ask(
                                      "Klartext anzeigen",
                                      "Die Werte dieser Datei sind danach im Klartext sichtbar, bis du zurück auf maskiert schaltest. Nach 5 Minuten wird automatisch wieder maskiert.",
                                      "Klartext anzeigen",
                                      () => setEnvRaw(true)
                                    )
                                  }
                                >
                                  Bearbeiten
                                </button>
                              </div>
                            </div>
                            <div className="env-list">
                              {envEntries(composeText).map((entry) => {
                                if (!entry.key) {
                                  return (
                                    <div key={entry.index} className="env-line mono">
                                      {entry.line || " "}
                                    </div>
                                  );
                                }
                                const visible = envShowAll || envRevealed[entry.key];
                                return (
                                  <div key={entry.index} className="env-row">
                                    <span className="env-key mono">{entry.key}</span>
                                    <span className="env-value mono">
                                      {visible ? entry.value || "(leer)" : "••••••••••"}
                                    </span>
                                    <button
                                      className="btn tiny ghost"
                                      onClick={() =>
                                        setEnvRevealed((prev) => ({
                                          ...prev,
                                          [entry.key]: !prev[entry.key],
                                        }))
                                      }
                                    >
                                      {visible ? "Verbergen" : "Anzeigen"}
                                    </button>
                                  </div>
                                );
                              })}
                            </div>
                          </div>
                        ) : (
                          <>
                            {composePath.toLowerCase().endsWith(".env") && (
                              <div style={{ display: "flex", gap: 8, marginBottom: 10 }}>
                                <span className="sub">Bearbeitungsmodus, Werte sind sichtbar.</span>
                                <button
                                  className="btn tiny"
                                  style={{ marginLeft: "auto" }}
                                  onClick={() => setEnvRaw(false)}
                                >
                                  Maskiert anzeigen
                                </button>
                              </div>
                            )}
                            <textarea
                              className="editor"
                              spellCheck={false}
                              value={composeText}
                              onChange={(e) => setComposeText(e.target.value)}
                              rows={18}
                            />
                          </>
                        )}

                        <div style={{ display: "flex", gap: 8, marginTop: 12 }}>
                          <button
                            className="btn primary"
                            disabled={savingCompose || !composePath || composeText === composeOriginal}
                            onClick={saveCompose}
                          >
                            {savingCompose ? "Speichere…" : "Speichern"}
                          </button>
                          <button
                            className="btn"
                            disabled={composeText === composeOriginal}
                            onClick={() => setComposeText(composeOriginal)}
                          >
                            Verwerfen
                          </button>
                          <button
                            className="btn"
                            disabled={applyingCompose || !composePath}
                            onClick={applyCompose}
                          >
                            {applyingCompose ? "Wende an…" : "Anwenden"}
                          </button>
                          <span className="sub" style={{ marginLeft: "auto", alignSelf: "center" }}>
                            Sicherung wird automatisch angelegt
                          </span>
                        </div>

                        {composeOutput && (
                          <pre className="logs" style={{ marginTop: 12, maxHeight: 220 }}>{composeOutput}</pre>
                        )}
                      </>
                    )}
                  </div>
                </div>
              )}
            </>
          )}

        </main>
      </div>

      {selected && (
        <div className="detail" onClick={() => setSelected(null)}>
          <div className="detail-panel" onClick={(e) => e.stopPropagation()}>
            <div className="detail-head">
              <div>
                <h3>{selected.name}</h3>
                <div className="sub mono">{selected.image} · {selected.id.slice(0, 12)}</div>
              </div>
              <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
                {selected.state === "running" ? (
                  <button className="btn tiny" onClick={() => act(selected, "restart")}>Restart</button>
                ) : (
                  <button className="btn tiny primary" onClick={() => act(selected, "start")}>Start</button>
                )}
                <button className="btn tiny ghost" onClick={() => setSelected(null)}>Schließen</button>
              </div>
            </div>
            <div className="tabs">
              <button className={`tab ${detailTab === "logs" ? "active" : ""}`} onClick={() => setDetailTab("logs")}>Logs</button>
              <button className={`tab ${detailTab === "stats" ? "active" : ""}`} onClick={() => setDetailTab("stats")}>Statistiken</button>
              <button className={`tab ${detailTab === "inspect" ? "active" : ""}`} onClick={() => setDetailTab("inspect")}>Inspect</button>
              {(selected.compose_files || []).length > 0 && (
                <button className={`tab ${detailTab === "compose" ? "active" : ""}`} onClick={() => setDetailTab("compose")}>Compose</button>
              )}
            </div>
            <div className="detail-body">
              {detailTab === "logs" && <pre className="logs">{logs}</pre>}
              {detailTab === "stats" && (
                stats ? (
                  <div className="stats-grid">
                    <div className="stat">
                      <div className="label">CPU</div>
                      <div className="value">{stats.cpu_percent.toFixed(1)} %</div>
                      <div className="bar"><span style={{ width: `${Math.min(100, stats.cpu_percent)}%` }} /></div>
                    </div>
                    <div className="stat">
                      <div className="label">Arbeitsspeicher</div>
                      <div className="value">{bytes(stats.mem_usage)}</div>
                      <div className="bar"><span style={{ width: `${Math.min(100, stats.mem_percent)}%` }} /></div>
                      <div className="sub" style={{ marginTop: 6 }}>von {bytes(stats.mem_limit)} ({stats.mem_percent.toFixed(1)} %)</div>
                    </div>
                    <div className="stat"><div className="label">Netzwerk empfangen</div><div className="value">{bytes(stats.net_rx)}</div></div>
                    <div className="stat"><div className="label">Netzwerk gesendet</div><div className="value">{bytes(stats.net_tx)}</div></div>
                    <div className="stat"><div className="label">Prozesse</div><div className="value">{stats.pids}</div></div>
                  </div>
                ) : (
                  <div className="empty">Lade Statistiken…</div>
                )
              )}
              {detailTab === "inspect" && <pre className="logs">{inspect}</pre>}
              {detailTab === "compose" && (
                <div>
                  {(selected.compose_files || []).length > 1 && (
                    <div className="field">
                      <label>Datei</label>
                      <select
                        value={composePath}
                        onChange={(e) => loadCompose(e.target.value)}
                        style={{ width: "100%", padding: "7px 10px", borderRadius: 8, border: "1px solid var(--line)", background: "var(--panel-soft)", color: "var(--text)" }}
                      >
                        {(selected.compose_files || []).map((file) => (
                          <option key={file} value={file}>{file}</option>
                        ))}
                      </select>
                    </div>
                  )}
                  {selected.compose_dir && (
                    <p className="sub mono" style={{ marginTop: 0 }}>{selected.compose_dir}</p>
                  )}
                  {composeError && <div className="banner"><span>⚠︎</span><div>{composeError}</div></div>}
                  <textarea
                    className="editor"
                    spellCheck={false}
                    value={composeText}
                    onChange={(e) => setComposeText(e.target.value)}
                    rows={20}
                  />
                  <div style={{ display: "flex", gap: 8, marginTop: 12 }}>
                    <button
                      className="btn primary"
                      disabled={savingCompose || composeText === composeOriginal || !composePath}
                      onClick={saveCompose}
                    >
                      {savingCompose ? "Speichere…" : "Speichern"}
                    </button>
                    <button
                      className="btn"
                      disabled={composeText === composeOriginal}
                      onClick={() => setComposeText(composeOriginal)}
                    >
                      Verwerfen
                    </button>
                    <span className="sub" style={{ marginLeft: "auto", alignSelf: "center" }}>
                      Sicherung wird automatisch angelegt
                    </span>
                  </div>
                </div>
              )}
            </div>
          </div>
        </div>
      )}

      {settingsOpen && (
        <div className="modal-wrap" onClick={() => setSettingsOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h2>Verbindung & Verhalten</h2>
            <p className="hint">Die Einstellungen werden lokal in deinem Benutzerordner gespeichert.</p>

            <div className="field">
              <label>Verbindungsart</label>
              <div className="seg">
                <button
                  type="button"
                  className={(!draft.use_ssh && (draft.host.startsWith("unix") || draft.host.startsWith("/"))) ? "active" : ""}
                  onClick={() => setDraft({ ...draft, use_ssh: false, tls: false, host: "unix:///var/run/docker.sock" })}
                >
                  Lokaler Socket
                </button>
                <button
                  type="button"
                  className={draft.use_ssh ? "active" : ""}
                  onClick={() => setDraft({ ...draft, use_ssh: true, tls: false })}
                >
                  SSH-Tunnel
                </button>
                <button
                  type="button"
                  className={(!draft.use_ssh && !draft.host.startsWith("unix") && !draft.host.startsWith("/")) ? "active" : ""}
                  onClick={() => setDraft({ ...draft, use_ssh: false, host: draft.host.startsWith("tcp") ? draft.host : "tcp://192.168.1.20:2375" })}
                >
                  TCP / TLS
                </button>
              </div>
            </div>

            {draft.use_ssh ? (
              <>
                <div className="row">
                  <div className="field" style={{ flex: 2 }}>
                    <label>SSH-Ziel</label>
                    <input
                      type="text"
                      value={draft.ssh_host}
                      onChange={(e) => setDraft({ ...draft, ssh_host: e.target.value })}
                      placeholder="benutzer@server.local"
                    />
                  </div>
                  <div className="field" style={{ flex: 1 }}>
                    <label>Port</label>
                    <input
                      type="number"
                      min={1}
                      max={65535}
                      value={draft.ssh_port}
                      onChange={(e) => setDraft({ ...draft, ssh_port: Number(e.target.value) })}
                    />
                  </div>
                </div>
                <div className="field">
                  <label>Socket auf dem Server</label>
                  <div className="row">
                    <input
                      type="text"
                      value={draft.ssh_socket}
                      onChange={(e) => setDraft({ ...draft, ssh_socket: e.target.value })}
                      placeholder="/var/run/docker.sock"
                    />
                    <button className="btn" style={{ flex: "0 0 auto" }} disabled={detecting} onClick={detectSocket}>
                      {detecting ? "Suche…" : "Suchen"}
                    </button>
                  </div>
                  <div className="help">Sucht den Socket automatisch auf dem Server, auch wenn er nicht unter /var/run/docker.sock liegt.</div>
                </div>
                <div className="field">
                  <label>Privater Schlüssel (optional)</label>
                  <input
                    type="text"
                    value={draft.ssh_key || ""}
                    onChange={(e) => setDraft({ ...draft, ssh_key: e.target.value })}
                    placeholder="~/.ssh/id_ed25519"
                  />
                  <div className="help">
                    Leer lassen, wenn der Schlüssel über ~/.ssh/config oder den ssh-agent kommt. Ein Schlüssel mit Passphrase muss im ssh-agent liegen (ssh-add).
                  </div>
                </div>
                <div className="help" style={{ marginBottom: 14 }}>
                  Die App öffnet selbst einen SSH-Tunnel und spricht den entfernten Docker-Socket darüber an. Es muss kein Docker-Port geöffnet werden. Voraussetzung ist eine Anmeldung per SSH-Schlüssel (eintrag in ~/.ssh/config oder ssh-agent).
                </div>
              </>
            ) : (
              <>
                <div className="field">
                  <label>Docker-Host</label>
                  <div className="row">
                    <input
                      type="text"
                      value={draft.host}
                      onChange={(e) => setDraft({ ...draft, host: e.target.value })}
                      placeholder="unix:///var/run/docker.sock"
                    />
                    {(draft.host.startsWith("unix") || draft.host.startsWith("/")) && (
                      <button className="btn" style={{ flex: "0 0 auto" }} disabled={detecting} onClick={detectSocket}>
                        {detecting ? "Suche…" : "Suchen"}
                      </button>
                    )}
                  </div>
                  <div className="help">
                    Lokal: <code>unix:///var/run/docker.sock</code> oder ein Socket-Pfad · Remote: <code>tcp://192.168.1.20:2375</code> · TLS: <code>tcp://host:2376</code>
                  </div>
                </div>

                <div className="switch">
                  <input type="checkbox" id="tls" checked={draft.tls} onChange={(e) => setDraft({ ...draft, tls: e.target.checked })} />
                  <label htmlFor="tls" style={{ margin: 0 }}>TLS verwenden (Client-Zertifikate)</label>
                </div>

                {draft.tls && (
                  <>
                    <div className="field">
                      <label>CA-Zertifikat</label>
                      <input type="text" value={draft.ca_cert || ""} onChange={(e) => setDraft({ ...draft, ca_cert: e.target.value })} placeholder="~/.docker/ca.pem" />
                    </div>
                    <div className="row">
                      <div className="field">
                        <label>Client-Zertifikat</label>
                        <input type="text" value={draft.client_cert || ""} onChange={(e) => setDraft({ ...draft, client_cert: e.target.value })} placeholder="cert.pem" />
                      </div>
                      <div className="field">
                        <label>Client-Schlüssel</label>
                        <input type="text" value={draft.client_key || ""} onChange={(e) => setDraft({ ...draft, client_key: e.target.value })} placeholder="key.pem" />
                      </div>
                    </div>
                  </>
                )}
              </>
            )}

            <div className="row">
              <div className="field">
                <label>Stop-Timeout (Sekunden)</label>
                <input
                  type="number"
                  min={1}
                  max={300}
                  value={draft.stop_timeout}
                  onChange={(e) => setDraft({ ...draft, stop_timeout: Number(e.target.value) })}
                />
                <div className="help">Wartezeit zwischen SIGTERM und SIGKILL beim Stoppen.</div>
              </div>
              <div className="field">
                <label>Aktualisierung (Sekunden)</label>
                <input type="number" min={2} max={120} value={draft.refresh_secs} onChange={(e) => setDraft({ ...draft, refresh_secs: Number(e.target.value) })} />
              </div>
            </div>

            <div className="field">
              <label>Dock-Symbol</label>
              <select
                value={draft.dock_mode}
                onChange={(e) => setDraft({ ...draft, dock_mode: e.target.value })}
                style={{ width: "100%", padding: "8px 11px", borderRadius: 8, border: "1px solid var(--line)", background: "var(--panel-soft)", color: "var(--text)" }}
              >
                <option value="window">Nur solange das Fenster offen ist</option>
                <option value="never">Nie, ausschließlich Menüleiste</option>
                <option value="always">Immer im Dock</option>
              </select>
              <div className="help">
                Bei "nur solange das Fenster offen ist" erscheint das Symbol beim Öffnen und verschwindet beim Schließen wieder.
              </div>
            </div>
            <div className="switch">
              <input type="checkbox" id="tray" checked={draft.tray_title} onChange={(e) => setDraft({ ...draft, tray_title: e.target.checked })} />
              <label htmlFor="tray" style={{ margin: 0 }}>Anzahl Container in der Menüleiste anzeigen</label>
            </div>
            <div className="switch">
              <input type="checkbox" id="stopped" checked={draft.show_stopped} onChange={(e) => setDraft({ ...draft, show_stopped: e.target.checked })} />
              <label htmlFor="stopped" style={{ margin: 0 }}>Gestoppte Container in der Liste anzeigen</label>
            </div>

            <div className="modal-actions">
              <button className="btn" disabled={busy === "test"} onClick={testConnection}>
                {busy === "test" ? "Teste…" : "Verbindung testen"}
              </button>
              <div className="right">
                <button className="btn ghost" onClick={() => setSettingsOpen(false)}>Abbrechen</button>
                <button className="btn primary" onClick={saveSettings}>Speichern</button>
              </div>
            </div>
          </div>
        </div>
      )}

      {newProject && (
        <div className="modal-wrap" onClick={() => setNewProject(null)}>
          <div className="modal" style={{ maxWidth: 620 }} onClick={(e) => e.stopPropagation()}>
            <h2>Neues Compose-Projekt</h2>
            <p className="hint">
              Legt einen Ordner mit docker-compose.yml auf dem Server an. Der Ordner erscheint danach in der Projektliste.
            </p>

            <div className="row">
              <div className="field" style={{ flex: 2 }}>
                <label>Projektname</label>
                <input
                  type="text"
                  value={newProject.name}
                  onChange={(e) => setNewProject({ ...newProject, name: e.target.value })}
                  placeholder="mein-stack"
                />
              </div>
              <div className="field" style={{ flex: 3 }}>
                <label>Zielordner</label>
                <input
                  type="text"
                  value={newProject.dir}
                  onChange={(e) => setNewProject({ ...newProject, dir: e.target.value })}
                  placeholder="/home/benutzer/docker"
                />
              </div>
            </div>

            <div className="field">
              <label>docker-compose.yml</label>
              <textarea
                className="editor"
                spellCheck={false}
                value={newProject.content}
                onChange={(e) => setNewProject({ ...newProject, content: e.target.value })}
                rows={12}
              />
            </div>

            <p className="sub mono" style={{ marginTop: 0 }}>
              {(newProject.dir || "…").replace(/\/$/, "") + "/" + (newProject.name || "…") + "/docker-compose.yml"}
            </p>

            <div className="modal-actions">
              <span />
              <div className="right">
                <button className="btn ghost" onClick={() => setNewProject(null)}>Abbrechen</button>
                <button
                  className="btn primary"
                  disabled={creating || !newProject.name.trim() || !newProject.dir.trim()}
                  onClick={createProject}
                >
                  {creating ? "Lege an…" : "Anlegen"}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {newNetwork && (
        <div className="modal-wrap" onClick={() => setNewNetwork(null)}>
          <div className="modal" style={{ maxWidth: 480 }} onClick={(e) => e.stopPropagation()}>
            <h2>Neues Netzwerk</h2>
            <p className="hint">Docker legt das Netzwerk direkt auf dem Server an.</p>

            <div className="field">
              <label>Name</label>
              <input
                type="text"
                value={newNetwork.name}
                onChange={(e) => setNewNetwork({ ...newNetwork, name: e.target.value })}
                placeholder="mein-netz"
              />
            </div>

            <div className="row">
              <div className="field">
                <label>Treiber</label>
                <select
                  value={newNetwork.driver}
                  onChange={(e) => setNewNetwork({ ...newNetwork, driver: e.target.value })}
                  style={{ width: "100%", padding: "8px 11px", borderRadius: 8, border: "1px solid var(--line)", background: "var(--panel-soft)", color: "var(--text)" }}
                >
                  <option value="bridge">bridge</option>
                  <option value="overlay">overlay</option>
                  <option value="macvlan">macvlan</option>
                  <option value="ipvlan">ipvlan</option>
                  <option value="host">host</option>
                  <option value="none">none</option>
                </select>
              </div>
              <div className="field">
                <label>Subnetz (optional)</label>
                <input
                  type="text"
                  value={newNetwork.subnet}
                  onChange={(e) => setNewNetwork({ ...newNetwork, subnet: e.target.value })}
                  placeholder="172.28.0.0/16"
                />
              </div>
            </div>

            <div className="switch">
              <input
                type="checkbox"
                id="net-internal"
                checked={newNetwork.internal}
                onChange={(e) => setNewNetwork({ ...newNetwork, internal: e.target.checked })}
              />
              <label htmlFor="net-internal" style={{ margin: 0 }}>Internes Netzwerk ohne Internetzugang</label>
            </div>

            <div className="modal-actions">
              <span />
              <div className="right">
                <button className="btn ghost" onClick={() => setNewNetwork(null)}>Abbrechen</button>
                <button
                  className="btn primary"
                  disabled={networkBusy === "create" || !newNetwork.name.trim()}
                  onClick={createNetwork}
                >
                  {networkBusy === "create" ? "Lege an…" : "Anlegen"}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {networkMembers && (
        <div className="modal-wrap" onClick={() => setNetworkMembers(null)}>
          <div className="modal" style={{ maxWidth: 560 }} onClick={(e) => e.stopPropagation()}>
            <h2>Container in {networkMembers.name}</h2>
            <p className="hint">
              Verbinden und trennen wirkt sofort. Ein laufender Container behält seine Adresse, bis er neu gestartet wird.
            </p>

            <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 380, overflow: "auto" }}>
              {containers.map((container) => {
                const connected = (container.networks || []).includes(networkMembers.name);
                const busy = networkBusy === networkMembers.id + ":" + container.id;
                return (
                  <div
                    key={container.id}
                    style={{ display: "flex", alignItems: "center", gap: 10, padding: "8px 10px", border: "1px solid var(--line)", borderRadius: 8 }}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div className="name">{container.name}</div>
                      <div className="sub mono">{container.image}</div>
                    </div>
                    <div style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 8 }}>
                      <span className={"pill " + (connected ? "green" : "")}>
                        {connected ? "verbunden" : "nicht verbunden"}
                      </span>
                      <button
                        className={"btn tiny " + (connected ? "danger" : "primary")}
                        disabled={busy}
                        onClick={() => toggleMembership(networkMembers, container, connected)}
                      >
                        {busy ? "…" : connected ? "Trennen" : "Verbinden"}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>

            <div className="modal-actions">
              <span />
              <div className="right">
                <button className="btn" onClick={() => setNetworkMembers(null)}>Schließen</button>
              </div>
            </div>
          </div>
        </div>
      )}

      {confirmState && (
        <div className="modal-wrap" onClick={() => setConfirmState(null)}>
          <div className="modal" style={{ maxWidth: 420 }} onClick={(e) => e.stopPropagation()}>
            <h2>{confirmState.title}</h2>
            <p className="hint">{confirmState.body}</p>
            <div className="modal-actions">
              <span />
              <div className="right">
                <button className="btn ghost" onClick={() => setConfirmState(null)}>Abbrechen</button>
                <button
                  className="btn primary"
                  onClick={() => {
                    const action = confirmState.action;
                    setConfirmState(null);
                    action();
                  }}
                >
                  {confirmState.label}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}
