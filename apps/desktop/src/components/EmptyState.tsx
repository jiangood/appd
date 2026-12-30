import type { ReactNode } from "react";
import styles from "./EmptyState.module.css";

type Props = {
  icon: ReactNode;
  title: string;
  description: string;
  /** Buttons under the description. */
  children?: ReactNode;
  /** The buttons one above the other at one width, for more than two. */
  isStacked?: boolean;
  /** Quieter actions under the buttons, as links. */
  links?: { label: string; onClick: () => void }[];
};

/** A column with nothing to show: an icon, a title, a line and actions. */
export function EmptyState({ icon, title, description, children, isStacked = false, links }: Props) {
  return (
    <div className={styles.empty}>
      <span className={styles.icon}>{icon}</span>
      <h2 className={styles.title}>{title}</h2>
      <p className={styles.description}>{description}</p>
      {children && <div className={`${styles.actions} ${isStacked ? styles.stacked : ""}`}>{children}</div>}
      {links && (
        <div className={styles.links}>
          {links.map((link) => (
            <button key={link.label} className={styles.link} onClick={link.onClick}>
              {link.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
