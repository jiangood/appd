import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import type { Appearance } from "../bindings";
import { commands } from "../bindings";
import { saveSettings, useSettings } from "../settings";
import { type SettingsSection, showAlert, showSheet } from "../ui";
import { useModal } from "./Dialog";
import { CircleHalfIcon, FolderIcon, GearIcon, GlobeIcon } from "./Icons";
import styles from "./SettingsDialog.module.css";

const sections: { id: SettingsSection; title: string; icon: ReactNode }[] = [
  { id: "general", title: "General", icon: <GearIcon size={13} /> },
  { id: "appearance", title: "Appearance", icon: <CircleHalfIcon size={13} /> },
  { id: "remote", title: "Remote", icon: <GlobeIcon size={13} /> },
  { id: "storage", title: "Storage", icon: <FolderIcon size={13} /> },
];

/** The log font sizes offered; settings.rs keeps the same list. */
const LOG_FONT_SIZES = [10, 11, 12, 13, 14, 16];

/**
 * Settings: a rail of sections and the selected one beside it. Changes
 * apply at once.
 */
export function SettingsDialog({
  initialSection = "general",
  onClose,
}: {
  initialSection?: SettingsSection;
  onClose: () => void;
}) {
  const [section, setSection] = useState<SettingsSection>(initialSection);
  const [version, setVersion] = useState<string | null>(null);
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  // Starts on the current section; Tab stays inside, Escape closes.
  const onKeyDown = useModal(panel, onClose);

  useEffect(() => {
    let isCurrent = true;
    void commands.appVersion().then((value) => {
      if (isCurrent) setVersion(value);
    });
    return () => {
      isCurrent = false;
    };
  }, []);

  return (
    <div className={styles.backdrop}>
      <div
        ref={panel}
        className={styles.window}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
      >
        <h2 id={titleId} className={styles.hidden}>
          Settings
        </h2>
        <nav className={styles.rail} aria-label="Settings sections">
          {sections.map((item) => (
            <button
              key={item.id}
              className={styles.railItem}
              aria-current={section === item.id}
              data-autofocus={section === item.id ? true : undefined}
              onClick={() => setSection(item.id)}
            >
              {item.icon}
              {item.title}
            </button>
          ))}
        </nav>
        <div className={styles.content}>
          {section === "general" && <GeneralSettings />}
          {section === "appearance" && <AppearanceSettings />}
          {section === "remote" && <RemoteSettings />}
          {section === "storage" && <StorageSettings />}
        </div>
        <span className={`mono ${styles.version}`}>{version ? `appd ${version}` : "appd"}</span>
        <button className={`button ${styles.done}`} onClick={onClose}>
          Done
        </button>
      </div>
    </div>
  );
}

function SectionHeader({ title, subtitle }: { title: string; subtitle: string }) {
  return (
    <header className={styles.sectionHeader}>
      <h3>{title}</h3>
      <p>{subtitle}</p>
    </header>
  );
}

/** A setting: its name and a line of explanation, the control on the right. */
function SettingsRow({ title, detail, children }: { title: string; detail?: ReactNode; children: ReactNode }) {
  return (
    <div className={styles.row}>
      <div className={styles.rowText}>
        <span>{title}</span>
        {detail && <span className={styles.detail}>{detail}</span>}
      </div>
      {children}
    </div>
  );
}

function GeneralSettings() {
  return (
    <>
      <SectionHeader title="General" subtitle="How appd works with the rest of your desktop." />
      <LoginSettings />
    </>
  );
}

/** Login: whether appd starts at sign-in, and whether that start runs Start All. */
function LoginSettings() {
  const settings = useSettings();
  const [atLogin, setAtLogin] = useState(settings.launchAtLogin);
  // A development build's exe isn't one to start at login.
  const isDev = import.meta.env.DEV;

  useEffect(() => {
    if (isDev) return;
    // The Run entry is the truth: a cleaned-up or restored entry wins over the saved setting.
    void isEnabled().then((enabled) => {
      setAtLogin(enabled);
      if (settings.launchAtLogin !== enabled) void saveSettings({ launchAtLogin: enabled });
    });
    // Once, when the dialog opens.
  }, []);

  const toggle = async (on: boolean) => {
    try {
      await (on ? enable() : disable());
      setAtLogin(on);
      await saveSettings({ launchAtLogin: on });
    } catch (error) {
      showAlert({ kind: "error", message: String(error) });
    }
  };

  if (isDev) return null;
  return (
    <>
      <SettingsRow
        title="Launch appd at login"
        detail="Starts appd in the notification area when you sign in; its window stays hidden."
      >
        <Switch label="Launch appd at login" isOn={atLogin} onChange={(on) => void toggle(on)} />
      </SettingsRow>
      <SettingsRow
        title="Start all services at login"
        detail="Only when appd starts by itself at login. Services with “Not in Start All” are skipped."
      >
        <Switch
          label="Start all services at login"
          isOn={settings.startAllOnLogin}
          onChange={(startAllOnLogin) => void saveSettings({ startAllOnLogin })}
        />
      </SettingsRow>
    </>
  );
}

/** LAN access for other appd instances, and the servers this one connects to. */
function RemoteSettings() {
  const settings = useSettings();
  const [password, setPassword] = useState(settings.lanPassword);
  const [address, setAddress] = useState<string | null>(null);

  useEffect(() => {
    if (!settings.lanAccess) return;
    let isCurrent = true;
    void commands.lanAddress().then((value) => {
      if (isCurrent) setAddress(value);
    });
    return () => {
      isCurrent = false;
    };
  }, [settings.lanAccess]);

  const savePassword = async () => {
    const next = password.trim();
    if (!next) return showAlert({ kind: "error", message: "Enter a password." });
    await saveSettings({ lanPassword: next });
  };

  const toggle = async (on: boolean) => {
    if (on && !settings.lanPassword) {
      showAlert({ kind: "error", message: "Set a password before turning on LAN access." });
      return;
    }
    if (on) {
      const next = password.trim();
      if (next && next !== settings.lanPassword && !(await saveSettings({ lanPassword: next }))) return;
      const ok = await saveSettings({ lanAccess: true });
      if (ok) setAddress(await commands.lanAddress());
    } else {
      await saveSettings({ lanAccess: false });
      setAddress(null);
    }
  };

  const switchTo = async (id: string | null) => {
    if (id === settings.activeServer) return;
    if (await saveSettings({ activeServer: id })) window.location.reload();
  };

  const remove = async (id: string) => {
    const servers = settings.servers.filter((server) => server.id !== id);
    const activeServer = settings.activeServer === id ? null : settings.activeServer;
    const wasActive = settings.activeServer === id;
    if (!(await saveSettings({ servers, activeServer }))) return;
    if (wasActive) window.location.reload();
  };

  return (
    <>
      <SectionHeader
        title="Remote"
        subtitle="Let another appd on your local network drive this one and manage its files, or connect to another appd."
      />
      <SettingsRow
        title="Allow LAN access"
        detail={
          settings.lanAccess
            ? address
              ? (
                  <>
                    Listening on <span className="mono">{address}</span>
                  </>
                )
              : "Listening on port 47820. No LAN address was found; check your network connection."
            : "Other appd apps on this network can connect with your password."
        }
      >
        <Switch label="Allow LAN access" isOn={settings.lanAccess} onChange={(on) => void toggle(on)} />
      </SettingsRow>
      <SettingsRow
        title="Access password"
        detail="Required to turn on LAN access. Other appd apps sign in with it."
      >
        <div className={styles.inlineForm}>
          <input
            className={styles.field}
            type="password"
            aria-label="Access password"
            placeholder="Password"
            autoComplete="off"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") void savePassword();
            }}
          />
          <button className="button" onClick={() => void savePassword()}>
            Save
          </button>
        </div>
      </SettingsRow>
      <p className={styles.caption}>SERVERS</p>
      {settings.servers.map((server) => (
        <div key={server.id} className={styles.serverItem}>
          <div className={styles.serverText}>
            <span>{server.name}</span>
            <span className={`mono ${styles.detail}`}>
              {server.host}:{server.port}
            </span>
          </div>
          <div className={styles.serverActions}>
            {server.id === settings.activeServer ? (
              <span className={styles.detail}>Active</span>
            ) : (
              <button className="button compact" onClick={() => void switchTo(server.id)}>
                Use
              </button>
            )}
            <button className="button compact" onClick={() => void remove(server.id)}>
              Remove
            </button>
          </div>
        </div>
      ))}
      {settings.servers.length === 0 && (
        <p className={`${styles.detail} ${styles.emptyServers}`}>No servers added yet.</p>
      )}
      <SettingsRow title="Add server" detail="Connect with its IP address, port and password.">
        <div className={styles.serverActions}>
          {settings.activeServer !== null && (
            <button className="button" onClick={() => void switchTo(null)}>
              This Computer
            </button>
          )}
          <button className="button" onClick={() => showSheet({ kind: "addServer" })}>
            Add Server…
          </button>
        </div>
      </SettingsRow>
    </>
  );
}

function StorageSettings() {
  const [folder, setFolder] = useState<string | null>(null);

  useEffect(() => {
    let isCurrent = true;
    void commands.storageFolder().then((path) => {
      if (isCurrent) setFolder(path);
    });
    return () => {
      isCurrent = false;
    };
  }, []);

  const open = async () => {
    const result = await commands.openStorageFolder();
    if (result.status === "error") showAlert({ kind: "error", message: result.error.message });
  };

  return (
    <>
      <SectionHeader
        title="Storage"
        subtitle="Projects, logs and Runs are kept here, never in your project folders."
      />
      <SettingsRow
        title="Data folder"
        detail={
          folder ? (
            <span className={`mono ${styles.path}`}>{folder}</span>
          ) : (
            "Reading the folder…"
          )
        }
      >
        <button className="button" aria-label="Open data folder" onClick={() => void open()}>
          Open Folder
        </button>
      </SettingsRow>
    </>
  );
}

function AppearanceSettings() {
  const settings = useSettings();
  return (
    <>
      <SectionHeader
        title="Appearance"
        subtitle="How appd looks. Service colours and state glyphs adapt to both themes."
      />
      <p className={styles.caption}>THEME</p>
      <div className={styles.tiles} role="radiogroup" aria-label="Theme">
        {(["system", "light", "dark"] as Appearance[]).map((appearance) => (
          <ThemeTile
            key={appearance}
            appearance={appearance}
            isSelected={settings.appearance === appearance}
            onSelect={() => void saveSettings({ appearance })}
          />
        ))}
      </div>
      <SettingsRow title="Log font size" detail="The log and the commands in service rows.">
        <select
          className={styles.select}
          aria-label="Log font size"
          value={settings.logFontSize}
          onChange={(event) => void saveSettings({ logFontSize: Number(event.target.value) })}
        >
          {LOG_FONT_SIZES.map((size) => (
            <option key={size} value={size}>
              {size} pt
            </option>
          ))}
        </select>
      </SettingsRow>
    </>
  );
}

/** A small picture of the window in a theme; System is half light, half dark. */
function ThemeTile({ appearance, isSelected, onSelect }: { appearance: Appearance; isSelected: boolean; onSelect: () => void }) {
  const title = { system: "System", light: "Light", dark: "Dark" }[appearance];
  return (
    <button
      className={styles.tile}
      role="radio"
      aria-checked={isSelected}
      aria-label={`${title} theme`}
      onClick={onSelect}
    >
      <span className={styles.preview} aria-hidden="true">
        <WindowSketch dark={appearance === "dark"} />
        {appearance === "system" && (
          <span className={styles.darkHalf}>
            <WindowSketch dark />
          </span>
        )}
      </span>
      <span>{title}</span>
    </button>
  );
}

function WindowSketch({ dark }: { dark: boolean }) {
  return (
    <span className={`${styles.sketch} ${dark ? styles.sketchDark : ""}`}>
      <span />
      <span />
      <span>
        <i className={styles.accentLine} />
        <i />
        <i />
      </span>
    </span>
  );
}

function Switch({ label, isOn, onChange }: { label: string; isOn: boolean; onChange: (isOn: boolean) => void }) {
  return (
    <button className={styles.switch} role="switch" aria-checked={isOn} aria-label={label} onClick={() => onChange(!isOn)}>
      <span />
    </button>
  );
}
