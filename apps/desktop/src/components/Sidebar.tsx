import { useId } from "react";
import type { CoreView } from "../core";
import type { SidebarSelection } from "../selection";
import { isActive } from "../status";
import { DesktopIcon, GlobeIcon } from "./Icons";
import styles from "./Sidebar.module.css";

type Props = {
  view: CoreView;
  selection: SidebarSelection;
  onSelect: (selection: SidebarSelection) => void;
};

/** The wordmark and navigation between Apps and Ports. */
export function Sidebar({ view, selection, onSelect }: Props) {
  const running = [...view.statuses.values()].filter((status) => isActive(status.state)).length;
  const listId = useId();
  const optionId = (key: string) => `${listId}-${key}`;
  const selectedKey = selection?.kind === "ports" ? "ports" : "apps";

  return (
    <nav className={styles.sidebar} aria-label="Sidebar" data-column="sidebar">
      <header className={styles.header}>
        <span className={styles.wordmark} aria-label="appd">
          appd<span className={styles.colon}>:</span>
        </span>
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
      </ul>
      {running > 0 && (
        <footer className={styles.footer}>
          <span className={`${styles.running} mono secondary`}>{running} running</span>
        </footer>
      )}
    </nav>
  );
}
