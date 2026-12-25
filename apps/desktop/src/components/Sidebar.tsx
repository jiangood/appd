import { useId } from "react";
import type { CoreView } from "../core";
import type { SidebarSelection } from "../selection";
import { saveSettings, useSettings } from "../settings";
import { isActive } from "../status";
import { showSheet } from "../ui";
import { ChevronIcon, DesktopIcon, FolderIcon, GlobeIcon } from "./Icons";
import { Menu } from "./Menu";
import styles from "./Sidebar.module.css";

type Props = {
  view: CoreView;
  selection: SidebarSelection;
  onSelect: (selection: SidebarSelection) => void;
};

/** The wordmark, server picker, and navigation between Apps, Ports and remote Files. */
export function Sidebar({ view, selection, onSelect }: Props) {
  const isRemote = useSettings().activeServer !== null;
  const running = [...view.statuses.values()].filter((status) => isActive(status.state)).length;
  const listId = useId();
  const optionId = (key: string) => `${listId}-${key}`;
  const selectedKey = selection?.kind === "ports" ? "ports" : selection?.kind === "files" && isRemote ? "files" : "apps";

  return (
    <nav className={styles.sidebar} aria-label="Sidebar" data-column="sidebar">
      <header className={styles.header}>
        <span className={styles.wordmark} aria-label="appd">
          appd<span className={styles.colon}>:</span>
        </span>
        <ServerPicker />
      </header>
      <ul
        className={styles.list}
        role="listbox"
        aria-label="Views"
        aria-activedescendant={optionId(selectedKey)}
        tabIndex={0}
      >
        <li
          id={optionId("apps")}
          className={`${styles.row} selectable`}
          role="option"
          aria-selected={selection === null}
          aria-label="Apps"
          onClick={() => onSelect(null)}
        >
          <DesktopIcon className={styles.portsIcon} size={14} />
          <span className={styles.name}>Apps</span>
        </li>
        <li
          id={optionId("ports")}
          className={`${styles.row} selectable`}
          role="option"
          aria-selected={selection?.kind === "ports"}
          aria-label="Ports"
          onClick={() => onSelect({ kind: "ports" })}
        >
          <GlobeIcon className={styles.portsIcon} size={14} />
          <span className={styles.name}>Ports</span>
        </li>
        {isRemote && (
          <li
            id={optionId("files")}
            className={`${styles.row} selectable`}
            role="option"
            aria-selected={selection?.kind === "files"}
            aria-label="Files"
            onClick={() => onSelect({ kind: "files" })}
          >
            <FolderIcon className={styles.portsIcon} size={14} />
            <span className={styles.name}>Files</span>
          </li>
        )}
      </ul>
      {running > 0 && (
        <footer className={styles.footer}>
          <span className={`${styles.running} mono secondary`}>{running} running</span>
        </footer>
      )}
    </nav>
  );
}

/** Switches between this computer and saved appd servers. */
function ServerPicker() {
  const settings = useSettings();
  const active = settings.servers.find((server) => server.id === settings.activeServer);
  const currentName = active?.name ?? "This Computer";
  const switchTo = async (id: string | null) => {
    if (id === settings.activeServer) return;
    const ok = await saveSettings({ activeServer: id });
    if (ok) window.location.reload();
  };
  return (
    <div className={styles.serverRow}>
      <Menu
        label={`Server: ${currentName}`}
        align="left"
        button={{
          className: styles.serverPicker,
          content: (
            <>
              {active ? <GlobeIcon size={12} /> : <DesktopIcon size={12} />}
              <span className={styles.serverName}>{currentName}</span>
              <ChevronIcon size={8} className={styles.serverChevron} />
            </>
          ),
        }}
        items={[
          {
            label: "This Computer",
            isChecked: settings.activeServer === null,
            onSelect: () => void switchTo(null),
          },
          ...settings.servers.map((server) => ({
            label: `${server.name} (${server.host}:${server.port})`,
            isChecked: server.id === settings.activeServer,
            onSelect: () => void switchTo(server.id),
          })),
          "separator" as const,
          { label: "Add Server…", onSelect: () => showSheet({ kind: "addServer" }) },
        ]}
      />
    </div>
  );
}
