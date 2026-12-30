import type { ReactNode } from "react";
import { showAlert } from "../ui";
import { DesktopIcon, GearIcon, NetworkIcon } from "./Icons";
import styles from "./Toolbar.module.css";

type Props = {
  title: string;
  subtitle?: string;
  /** Over the log, right-aligned. */
  actions?: ReactNode;
  /** After Ports, before Settings. */
  config?: ReactNode;
  onShowPorts?: () => void;
  onShowApps?: () => void;
};

/**
 * The window's toolbar: one strip across the Apps column and the log,
 * its title over the column and its actions over the log, with Settings at
 * the window's top right.
 */
export function Toolbar({ title, subtitle, actions, config, onShowPorts, onShowApps }: Props) {
  return (
    <>
      <div className={styles.title}>
        <h1>{title}</h1>
        {subtitle && <span className="secondary">{subtitle}</span>}
      </div>
      <div className={styles.actions}>
        {actions}
        {onShowPorts && (
          <>
            {actions && <span className={styles.divider} aria-hidden="true" />}
            <button className="button" title="Listening ports on this computer" onClick={onShowPorts}>
              <NetworkIcon size={12} />
              Ports
            </button>
          </>
        )}
        {onShowApps && (
          <button className="button" onClick={onShowApps}>
            <DesktopIcon size={12} />
            Apps
          </button>
        )}
        {config && (
          <>
            <span className={styles.divider} aria-hidden="true" />
            {config}
          </>
        )}
        <span className={styles.divider} aria-hidden="true" />
        <button className="iconButton" aria-label="Settings" title="Settings" onClick={() => showAlert({ kind: "settings" })}>
          <GearIcon size={15} />
        </button>
      </div>
    </>
  );
}
