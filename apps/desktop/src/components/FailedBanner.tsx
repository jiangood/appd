import { start } from "../actions";
import type { App, Run } from "../bindings";
import type { LogBuffer } from "../log/buffer";
import { failureExcerpt, failureTitle, runDuration } from "../status";
import { ClearIcon } from "./Icons";
import { StateGlyph } from "./StateGlyph";
import styles from "./FailedBanner.module.css";

type Props = {
  app: App;
  run: Run;
  failureMessage: string | null;
  buffer: LogBuffer;
  onHide: () => void;
};

/** Why an App Failed: what ended it and when, the error lines from its output, and Start. */
export function FailedBanner({ app, run, failureMessage, buffer, onHide }: Props) {
  const excerpt = failureExcerpt(buffer.lines);
  const duration = runDuration(run);
  return (
    <div className={styles.banner} role="region" aria-label={`Why ${app.key} failed`}>
      <div className={styles.line}>
        <StateGlyph state="failed" />
        <span className={styles.title}>{failureTitle(app, run, failureMessage)}</span>
        {duration && <span className={`${styles.duration} secondary`}>{duration}</span>}
        <span className={styles.spacer} />
        <button className="button compact accent" onClick={() => void start(app.id, null)}>
          Start
        </button>
        <button className={styles.hide} aria-label="Hide" title="Hide" onClick={onHide}>
          <ClearIcon size={13} />
        </button>
      </div>
      {excerpt.length > 0 && (
        <pre className={styles.excerpt}>
          {excerpt.map((line, index) => (
            <div key={index}>{line}</div>
          ))}
        </pre>
      )}
    </div>
  );
}
