import { useState, useEffect } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { useAria2 } from "../context/Aria2Provider";
import type { Aria2Option, Settings } from "../types";
import { CloseIcon, FolderIcon, TrashIcon, PlusIcon } from "../lib/icons";

const SPEED_LIMITS: { label: string; value: number }[] = [
  { label: "Unlimited", value: 0 },
  { label: "128 KB/s", value: 128 * 1024 },
  { label: "512 KB/s", value: 512 * 1024 },
  { label: "1 MB/s", value: 1024 * 1024 },
  { label: "5 MB/s", value: 5 * 1024 * 1024 },
  { label: "10 MB/s", value: 10 * 1024 * 1024 },
  { label: "50 MB/s", value: 50 * 1024 * 1024 },
];

interface Props {
  onClose: () => void;
}

type TabKey = "general" | "scheduler" | "extension" | "aria2";

const OPTION_GROUP_ORDER = [
  "basic",
  "http",
  "https",
  "ftp",
  "metalink",
  "bittorrent",
  "cookie",
  "hook",
  "file",
  "rpc",
  "checksum",
  "advanced",
  "experimental",
  "deprecated",
];

const OPTION_GROUP_LABELS: Record<string, string> = {
  basic: "Basic",
  http: "HTTP / FTP / SFTP",
  https: "HTTPS",
  ftp: "FTP / SFTP",
  metalink: "Metalink",
  bittorrent: "BitTorrent",
  cookie: "Cookies",
  hook: "Hooks",
  file: "File",
  rpc: "RPC",
  checksum: "Checksum",
  advanced: "Advanced",
  experimental: "Experimental",
  deprecated: "Deprecated",
};

function primaryGroup(tags: string[]): string {
  for (const tag of OPTION_GROUP_ORDER) {
    if (tags.includes(tag)) return tag;
  }
  return "advanced";
}

const MANAGED_IN_GENERAL: Record<string, true> = {
  dir: true,
  split: true,
  "max-concurrent-downloads": true,
  "max-overall-download-limit": true,
  "all-proxy": true,
};

function OptionField({
  option,
  value,
  onChange,
}: {
  option: Aria2Option;
  value: string;
  onChange: (value: string) => void;
}) {
  const defaultLabel = option.default ? `Default: ${option.default}` : "aria2 default";
  const placeholder = option.default ?? option.possible ?? "aria2 default";

  let control: React.ReactNode;
  if (option.managed) {
    control = (
      <span className="aria2-managed">
        {MANAGED_IN_GENERAL[option.name] ? "Set in General" : "Managed by Bits"}
      </span>
    );
  } else if (option.kind === "boolean") {
    control = (
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{defaultLabel}</option>
        <option value="true">true</option>
        <option value="false">false</option>
      </select>
    );
  } else if (option.kind === "select" && option.possible) {
    const values = option.possible
      .split(",")
      .map((v) => v.trim())
      .filter(Boolean);
    control = (
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{defaultLabel}</option>
        {values.map((v) => (
          <option key={v} value={v}>
            {v}
          </option>
        ))}
      </select>
    );
  } else if (option.kind === "number" && option.possible) {
    const range = option.possible.match(/^(\d+)-(\d+|\*)$/);
    control = (
      <input
        type="number"
        min={range?.[1]}
        max={range?.[2] === "*" ? undefined : range?.[2]}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  } else {
    control = (
      <input
        value={value}
        placeholder={placeholder}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  }

  return (
    <div className={`aria2-option ${option.managed ? "is-managed" : ""}`}>
      <div className="aria2-option-info">
        <div className="aria2-option-name">
          <code>--{option.name}</code>
          {option.short && <span className="aria2-short">-{option.short}</span>}
          {option.restart && !option.managed && (
            <span className="aria2-pill">restart</span>
          )}
        </div>
        <p className="aria2-option-desc">{option.description}</p>
      </div>
      <div className="aria2-option-control">
        {control}
        {!option.managed && value !== "" && (
          <button
            className="aria2-reset"
            onClick={() => onChange("")}
            title="Use aria2 default"
          >
            ×
          </button>
        )}
      </div>
    </div>
  );
}

export default function SettingsModal({ onClose }: Props) {
  const { settings, updateSettings, getVault, updateVault, getAria2Options } =
    useAria2();
  const [activeTab, setActiveTab] = useState<TabKey>("general");
  const [form, setForm] = useState<Settings>(() =>
    settings
      ? { ...settings }
      : {
          default_dir: "",
          default_split: 16,
          max_concurrent_downloads: 3,
          global_speed_limit: 0,
          notify_on_complete: true,
          watch_clipboard: true,
          auto_categorize: true,
          schedule_enabled: false,
          schedule_start_time: "01:00",
          schedule_stop_time: "07:00",
          shutdown_on_finish: false,
          close_to_tray: true,
          global_proxy: "",
          aria2_options: {},
          youtube_cookie: "",
        },
  );
  const [vault, setVault] = useState<any[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [catalog, setCatalog] = useState<Aria2Option[] | null>(null);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [optionQuery, setOptionQuery] = useState("");

  useEffect(() => {
    if (activeTab === "extension") {
        getVault().then(setVault).catch(() => {});
    }
  }, [activeTab, getVault]);

  useEffect(() => {
    if (activeTab === "aria2" && catalog === null && catalogError === null) {
      getAria2Options()
        .then(setCatalog)
        .catch((e) => setCatalogError(String(e)));
    }
  }, [activeTab, catalog, catalogError, getAria2Options]);

  const addVaultEntry = () => {
    const newEntry = { domain: "", auth_user: "", auth_pass: "", cookies: "" };
    setVault([...vault, newEntry]);
  };

  const updateVaultEntry = (index: number, key: string, value: string) => {
    const next = [...vault];
    next[index][key] = value;
    setVault(next);
  };

  const removeVaultEntry = (index: number) => {
    setVault(vault.filter((_, i) => i !== index));
  };


  const set = <K extends keyof Settings>(key: K, value: Settings[K]) =>
    setForm((f) => ({ ...f, [key]: value }));

  const setOption = (name: string, value: string) =>
    setForm((f) => {
      const next = { ...f.aria2_options };
      if (value === "") {
        delete next[name];
      } else {
        next[name] = value;
      }
      return { ...f, aria2_options: next };
    });

  const browse = async () => {
    const dir = await open({ directory: true, title: "Choose default folder" });
    if (typeof dir === "string") set("default_dir", dir);
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await updateSettings(form);
      await updateVault(vault);
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  const query = optionQuery.trim().toLowerCase();
  const visibleOptions = (catalog ?? []).filter(
    (option) =>
      !query ||
      option.name.includes(query) ||
      option.description.toLowerCase().includes(query) ||
      option.tags.some((tag) => tag.includes(query)),
  );
  const optionGroups = OPTION_GROUP_ORDER.map((tag) => ({
    tag,
    options: visibleOptions.filter(
      (option) => primaryGroup(option.tags) === tag,
    ),
  })).filter((group) => group.options.length > 0);

  return (
    <div className="modal-overlay" onMouseDown={onClose}>
      <div className="modal modal-settings" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2>Settings</h2>
          <button className="icon-btn" onClick={onClose} title="Close">
            <CloseIcon width={16} height={16} />
          </button>
        </div>

        <div className="settings-tabs">
          <button
            className={`settings-tab ${activeTab === "general" ? "active" : ""}`}
            onClick={() => setActiveTab("general")}
          >
            General
          </button>
          <button
            className={`settings-tab ${activeTab === "scheduler" ? "active" : ""}`}
            onClick={() => setActiveTab("scheduler")}
          >
            Scheduler & Power
          </button>
          <button
            className={`settings-tab ${activeTab === "extension" ? "active" : ""}`}
            onClick={() => setActiveTab("extension")}
          >
            Browser Extension
          </button>
          <button
            className={`settings-tab ${activeTab === "aria2" ? "active" : ""}`}
            onClick={() => setActiveTab("aria2")}
          >
            aria2 Options
          </button>
        </div>

        <div className="modal-body">
          {activeTab === "general" && (
            <>
              <div className="field-row">
                <label className="field grow">
                  <span className="field-label">Default download folder</span>
                  <input
                    value={form.default_dir}
                    onChange={(e) => set("default_dir", e.target.value)}
                    placeholder="System Downloads folder"
                    spellCheck={false}
                  />
                </label>
                <button className="btn browse-btn" onClick={browse} title="Browse">
                  <FolderIcon width={15} height={15} />
                </button>
              </div>

              <div className="field-row">
                <label className="field">
                  <span className="field-label">Connections per download</span>
                  <input
                    type="number"
                    min={1}
                    max={64}
                    value={form.default_split}
                    onChange={(e) =>
                      set(
                        "default_split",
                        Math.min(64, Math.max(1, Number(e.target.value) || 16)),
                      )
                    }
                  />
                </label>
                <label className="field">
                  <span className="field-label">Max concurrent downloads</span>
                  <input
                    type="number"
                    min={1}
                    max={16}
                    value={form.max_concurrent_downloads}
                    onChange={(e) =>
                      set(
                        "max_concurrent_downloads",
                        Math.min(16, Math.max(1, Number(e.target.value) || 3)),
                      )
                    }
                  />
                </label>
              </div>

              <label className="field">
                <span className="field-label">Global download speed limit</span>
                <select
                  className="select"
                  value={form.global_speed_limit}
                  onChange={(e) =>
                    set("global_speed_limit", Number(e.target.value))
                  }
                >
                  {SPEED_LIMITS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </label>

              <label className="field">
                <span className="field-label">Global Proxy (e.g. socks5://127.0.0.1:1080)</span>
                <input
                  value={form.global_proxy}
                  onChange={(e) => set("global_proxy", e.target.value)}
                  placeholder="Leave empty to use direct connection"
                  spellCheck={false}
                />
              </label>

              <label className="field">
                <span className="field-label">YouTube cookie (cookies.txt)</span>
                <textarea
                  value={form.youtube_cookie}
                  onChange={(e) => set("youtube_cookie", e.target.value)}
                  placeholder="Paste a Netscape cookies.txt exported for youtube.com, a cookies.txt path, or a browser name (chrome / firefox / edge)"
                  spellCheck={false}
                  rows={5}
                />
              </label>
              <p className="field-hint">
                Used automatically for YouTube stream downloads — set it once and you
                won't be asked again. To obtain it: sign in to YouTube in your browser,
                export the site's cookies as a <code>cookies.txt</code> file with a
                Netscape-format extension (e.g. "Get cookies.txt LOCALLY"), then paste
                the whole file here. Keep it private — it acts as your login session.
                Leave empty unless YouTube asks you to sign in.
              </p>

              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Auto-categorize downloads</span>
                  <span className="toggle-sub">
                    Organize downloads into subfolders (Videos, Documents, Music, Archives, Programs)
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={form.auto_categorize}
                  onChange={(e) => set("auto_categorize", e.target.checked)}
                />
              </label>

              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Completion notifications</span>
                  <span className="toggle-sub">Notify when a download finishes</span>
                </span>
                <input
                  type="checkbox"
                  checked={form.notify_on_complete}
                  onChange={(e) => set("notify_on_complete", e.target.checked)}
                />
              </label>

              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Close to System Tray</span>
                  <span className="toggle-sub">
                    Keep downloading in the background when closing the window
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={form.close_to_tray}
                  onChange={(e) => set("close_to_tray", e.target.checked)}
                />
              </label>

              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Watch clipboard</span>
                  <span className="toggle-sub">
                    Suggest adding URLs / magnet links you copy
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={form.watch_clipboard}
                  onChange={(e) => set("watch_clipboard", e.target.checked)}
                />
              </label>
            </>
          )}

          {activeTab === "scheduler" && (
            <>
              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Download Scheduler</span>
                  <span className="toggle-sub">
                    Automatically download only during scheduled off-peak hours
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={form.schedule_enabled}
                  onChange={(e) => set("schedule_enabled", e.target.checked)}
                />
              </label>

              {form.schedule_enabled && (
                <div className="field-row schedule-time-row">
                  <label className="field grow">
                    <span className="field-label">Start time</span>
                    <input
                      type="time"
                      value={form.schedule_start_time}
                      onChange={(e) => set("schedule_start_time", e.target.value)}
                    />
                  </label>
                  <label className="field grow">
                    <span className="field-label">Stop time</span>
                    <input
                      type="time"
                      value={form.schedule_stop_time}
                      onChange={(e) => set("schedule_stop_time", e.target.value)}
                    />
                  </label>
                </div>
              )}

              <label className="toggle-row">
                <span>
                  <span className="toggle-title">Auto-shutdown PC on finish</span>
                  <span className="toggle-sub">
                    Put PC to sleep or shutdown when all active downloads complete
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={form.shutdown_on_finish}
                  onChange={(e) => set("shutdown_on_finish", e.target.checked)}
                />
              </label>
            </>
          )}

          {activeTab === "extension" && (
            <div className="extension-guide">
              <div className="extension-guide-intro">
                <strong>Credentials Vault</strong>
                <p>Saved cookies & credentials for automatic header injection.</p>
              </div>
              
              <div className="vault-list">
                {vault.map((entry, i) => (
                    <div key={i} className="vault-entry">
                        <input value={entry.domain} placeholder="Domain (e.g. example.com)" onChange={(e) => updateVaultEntry(i, "domain", e.target.value)} />
                        <input value={entry.auth_user || ""} placeholder="Auth User" onChange={(e) => updateVaultEntry(i, "auth_user", e.target.value)} />
                        <input type="password" value={entry.auth_pass || ""} placeholder="Auth Pass" onChange={(e) => updateVaultEntry(i, "auth_pass", e.target.value)} />
                        <input value={entry.cookies || ""} placeholder="Cookies (name=value;...)" onChange={(e) => updateVaultEntry(i, "cookies", e.target.value)} />
                        <button className="icon-btn danger" onClick={() => removeVaultEntry(i)}><TrashIcon/></button>
                    </div>
                ))}
                <button className="btn btn-sm" onClick={addVaultEntry}><PlusIcon/> Add Entry</button>
              </div>
            </div>
          )}

          {activeTab === "aria2" && (
            <div className="aria2-options">
              <p className="field-hint">
                Every option supported by the bundled aria2c. Empty fields use
                aria2 defaults. Options marked <b>restart</b> only take effect
                after the app restarts; the rest are applied immediately.
              </p>

              <input
                className="aria2-search"
                value={optionQuery}
                onChange={(e) => setOptionQuery(e.target.value)}
                placeholder="Search options…"
                spellCheck={false}
              />

              {catalogError && <div className="form-error">{catalogError}</div>}
              {!catalog && !catalogError && (
                <div className="aria2-loading">Loading aria2 options…</div>
              )}

              {optionGroups.map((group) => (
                <section key={group.tag} className="aria2-group">
                  <h3 className="aria2-group-title">
                    {OPTION_GROUP_LABELS[group.tag] ?? group.tag}
                    <span className="aria2-count">{group.options.length}</span>
                  </h3>
                  {group.options.map((option) => (
                    <OptionField
                      key={option.name}
                      option={option}
                      value={form.aria2_options[option.name] ?? ""}
                      onChange={(value) => setOption(option.name, value)}
                    />
                  ))}
                </section>
              ))}

              {catalog && visibleOptions.length === 0 && (
                <div className="aria2-empty">No options match “{optionQuery}”.</div>
              )}
            </div>
          )}

          {error && <div className="form-error">{error}</div>}
        </div>

        <div className="modal-footer">
          <button className="btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="btn btn-primary" onClick={save} disabled={busy}>
            {busy ? "Saving…" : "Save settings"}
          </button>
        </div>
      </div>
    </div>
  );
}
