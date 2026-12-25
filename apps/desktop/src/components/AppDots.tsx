import styles from "./AppDots.module.css";
import { appColor } from "./AppsColumn";

/** Every App as a cluster of their colours (the first four); inactive ones faded. */
export function AppDots({ active }: { active: boolean[] }) {
  return (
    <span className={styles.dots} aria-hidden="true">
      {active.slice(0, 4).map((isActive, index) => (
        <span
          key={index}
          className={styles.dot}
          style={{ background: appColor(index), opacity: isActive ? 1 : 0.35 }}
        />
      ))}
    </span>
  );
}
