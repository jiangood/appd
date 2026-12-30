import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import type { Appearance } from "../bindings";
import { commands } from "../bindings";
import { saveSettings, useSettings } from "../settings";
import { type SettingsSection, showAlert } from "../ui";
import { checkForUpdate, type DirectUpdate, type UpdateCheck } from "../updates";
import { useModal } from "./Dialog";
import { CircleHalfIcon, FolderIcon, GearIcon, UpdateIcon } from "./Icons";
import styles from "./SettingsDialog.module.css";

const sections: { id: SettingsSection; title: string; icon: ReactNode }[] = [
  { id: "general", title: "General", icon: <GearIcon size={13} /> },
  { id: "appearance", title: "Appearance", icon: <CircleHalfIcon size={13} /> },
  { id: "storage", title: "Storage", icon: <FolderIcon size={13} /> },
  { id: "updates", title: "Updates", icon: <UpdateIcon size={13} /> },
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
          {section === "storage" && <StorageSettings />}
          {section === "updates" && <UpdatesSettings currentVersion={version} />}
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
function SettingsRow({ title, detail, children }: { title: string; detail?: ReactNode; children?: ReactNode }) {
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
        title="Start all apps at login"
        detail="Only when appd starts by itself at login. Apps with “Not in Start All” are skipped."
      >
        <Switch
          label="Start all apps at login"
          isOn={settings.startAllOnLogin}
          onChange={(startAllOnLogin) => void saveSettings({ startAllOnLogin })}
        />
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
        subtitle="config.json and the logs and Run records are kept here, never in your app folders."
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

type UpdateStatus = { kind: "idle" } | { kind: "checking" } | UpdateCheck;

/** Updates: checks GitHub Releases when asked, then opens the download or upgrades directly. */
function UpdatesSettings({ currentVersion }: { currentVersion: string | null }) {
  const [status, setStatus] = useState<UpdateStatus>({ kind: "idle" });
  const [installing, setInstalling] = useState(false);
  const [installError, setInstallError] = useState<string | null>(null);
  const available = status.kind === "available" ? status.update : null;
  const direct = available?.direct ?? null;

  const check = async () => {
    if (!currentVersion) return;
    setInstalling(false);
    setInstallError(null);
    setStatus({ kind: "checking" });
    setStatus(await checkForUpdate(currentVersion));
  };

  const open = async (url: string) => {
    const result = await commands.openUrl(url);
    if (result.status === "error") showAlert({ kind: "error", message: result.error.message });
  };

  const install = async (update: DirectUpdate) => {
    setInstalling(true);
    setInstallError(null);
    const result = await commands.installUpdate(update.url, update.sha256);
    if (result.status === "error") {
      setInstalling(false);
      setInstallError(result.error.message);
    }
  };

  let detail: ReactNode;
  switch (status.kind) {
    case "idle":
      detail = "Checks GitHub Releases for a newer version.";
      break;
    case "checking":
      detail = "Checking GitHub Releases…";
      break;
    case "upToDate":
      detail = "You’re running the latest version of appd.";
      break;
    case "available":
      detail = `appd ${status.update.version} is available.`;
      break;
    case "failed":
      detail = status.message;
      break;
  }

  return (
    <>
      <SectionHeader title="Updates" subtitle="appd checks GitHub Releases only when you ask." />
      <SettingsRow
        title="Current version"
        detail={currentVersion ? <span className="mono">appd {currentVersion}</span> : "Reading the version…"}
      />
      <SettingsRow
        title="Check for updates"
        detail={
          <span role={status.kind === "failed" ? "alert" : "status"} className={styles.detail}>
            {detail}
          </span>
        }
      >
        {status.kind === "available" ? (
          <div className={styles.rowActions}>
            {status.update.downloadUrl !== status.update.notesUrl && (
              <button className="button" disabled={installing} onClick={() => void open(status.update.notesUrl)}>
                Release Notes
              </button>
            )}
            <button className="button accent" disabled={installing} onClick={() => void open(status.update.downloadUrl)}>
              Download
            </button>
          </div>
        ) : (
          <button
            className="button"
            disabled={status.kind === "checking" || !currentVersion}
            onClick={() => void check()}
          >
            {status.kind === "checking" ? "Checking…" : status.kind === "idle" ? "Check for Updates" : "Check Again"}
          </button>
        )}
      </SettingsRow>
      {available && direct && (
        <SettingsRow
          title="Install update"
          detail={
            <span role={installError ? "alert" : "status"} className={styles.detail}>
              {installing
                ? `Downloading and installing appd ${available.version}… appd will close and reopen.`
                : (installError ?? `Installs appd ${available.version}, stops running apps, and reopens appd.`)}
            </span>
          }
        >
          <button
            className="button accent"
            disabled={installing}
            onClick={() => void install(direct)}
          >
            {installing ? "Installing…" : "Upgrade Now"}
          </button>
        </SettingsRow>
      )}
    </>
  );
}

function AppearanceSettings() {
  const settings = useSettings();
  return (
    <>
      <SectionHeader
        title="Appearance"
        subtitle="How appd looks. App colours and state glyphs adapt to both themes."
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
      <SettingsRow title="Log font size" detail="The log and the commands in app rows.">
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
