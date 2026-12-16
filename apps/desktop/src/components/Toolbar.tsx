import type { ReactNode } from "react";
import { SHORTCUTS, shortcutLabel } from "../keyboard";
import { toggleMonitoring, useMonitoring } from "../monitoring";
import { showAlert } from "../ui";
import { GaugeIcon, GearIcon } from "./Icons";
import styles from "./Toolbar.module.css";

type Props = {
  title: string;
  subtitle?: string;
  /** Over the log, right-aligned. */
  actions?: ReactNode;
};

/**
 * The window's toolbar: one strip across the Services column and the log,
 * its title over the column and its actions over the log, with the monitor
 * and Settings at the window's top right.
 */
export function Toolbar({ title, subtitle, actions }: Props) {
  const isMonitoring = useMonitoring();
  return (
    <>
      <div className={styles.title}>
        <h1>{title}</h1>
        {subtitle && <span className="secondary">{subtitle}</span>}
      </div>
      <div className={styles.actions}>
        {actions}
        <button
          className={`iconButton ${styles.monitor}`}
          aria-label="Monitor CPU and Memory"
          aria-pressed={isMonitoring}
          title={`Monitor CPU and Memory (${shortcutLabel(SHORTCUTS.monitor)})`}
          onClick={toggleMonitoring}
        >
          <GaugeIcon size={15} />
        </button>
        <button className="iconButton" aria-label="Settings" title="Settings" onClick={() => showAlert({ kind: "settings" })}>
          <GearIcon size={15} />
        </button>
      </div>
    </>
  );
}
