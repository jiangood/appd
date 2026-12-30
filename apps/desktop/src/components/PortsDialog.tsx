import { useId, useRef } from "react";
import type { CoreView } from "../core";
import { useModal } from "./Dialog";
import { NetworkIcon } from "./Icons";
import { PortsView } from "./PortsView";
import styles from "./PortsDialog.module.css";

type Props = {
  view: CoreView;
  onClose: () => void;
};

/** The Ports view in a modal, so it doesn't replace the Apps screen. */
export function PortsDialog({ view, onClose }: Props) {
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const onKeyDown = useModal(panel, onClose);

  return (
    <div className={styles.backdrop}>
      <div
        ref={panel}
        className={styles.panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
      >
        <header className={styles.header}>
          <span className={styles.icon}>
            <NetworkIcon size={16} />
          </span>
          <h2 id={titleId} className={styles.title}>
            Ports
          </h2>
          <button className="button" onClick={onClose} data-autofocus>
            Close
          </button>
        </header>
        <div className={styles.body}>
          <PortsView view={view} />
        </div>
      </div>
    </div>
  );
}
