import { type CSSProperties, type ReactNode, useEffect, useRef, useState } from "react";
import { start, startAll } from "../actions";
import { commands, type Id, type LogSource, type Run } from "../bindings";
import { type CoreView, appStatus, findApp } from "../core";
import { SHORTCUTS, shortcutLabel } from "../keyboard";
import type { LogBuffer } from "../log/buffer";
import { lineMatches } from "../log/segments";
import { useLog } from "../log/useLog";
import type { AppSelection } from "../selection";
import { logRowHeight, useSettings } from "../settings";
import { hasPortWarning, isActive, lineText, portChangeExplanation, statusSummary } from "../status";
import { showAlert } from "../ui";
import { AppDots } from "./AppDots";
import { appColor } from "./AppsColumn";
import { KeyTip } from "./EmptyState";
import { FailedBanner } from "./FailedBanner";
import { ClearIcon, FilterIcon, PlayIcon } from "./Icons";
import { type LogPrefix, LogView } from "./LogView";
import { Menu } from "./Menu";
import { AppStatsButton } from "./Stats";
import styles from "./LogPane.module.css";

const FIND = shortcutLabel({ code: "KeyF" });

type Props = { view: CoreView; selection: AppSelection };

/** The selected App's latest Run, or every App in one stream. */
export function LogPane({ view, selection }: Props) {
  const settings = useSettings();
  const found = selection.kind === "app" ? findApp(view, selection.appId) : null;
  const index = found?.index ?? -1;
  const app = found?.app;
  const status = app ? appStatus(view, app.id) : undefined;
  const runId = status?.run?.id;
  const [filter, setFilter] = useState("");
  const [clearCount, setClearCount] = useState(0);
  const [hiddenBannerRunId, setHiddenBannerRunId] = useState<Id | null>(null);
  const filterField = useRef<HTMLInputElement>(null);

  let key: string;
  let source: LogSource | null;
  const appIds = app ? [app.id] : view.apps.map((a) => a.id);
  if (app) {
    key = `run:${runId ?? `none:${app.id}`}:${clearCount}`;
    source = runId ? { kind: "run", runId } : null;
  } else {
    key = `apps:${appIds.join(",")}:${clearCount}`;
    source = { kind: "apps", appIds };
  }
  const buffer = useLog(key, source);
  const linePrefixes = app ? undefined : prefixes(view);
  const isAnyActive = view.apps.some((a) => isActive(appStatus(view, a.id).state));

  const clearLogs = async () => {
    const result = await commands.clearLogs(appIds);
    if (result.status === "error") showAlert({ kind: "error", message: result.error.message });
    setClearCount((count) => count + 1);
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const isFind = (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f";
      const isClear = event.ctrlKey && event.key.toLowerCase() === "l";
      if (!isFind && !isClear) return;
      event.preventDefault();
      if (isFind) filterField.current?.focus();
      else void clearLogs();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const header =
    app && status ? (
      <>
        <span className={styles.swatch} style={{ "--app": appColor(index) } as CSSProperties} aria-hidden="true" />
        <span className={styles.title}>{app.key}</span>
        <span
          className={`${styles.summary} ${status.state === "failed" ? styles.failed : hasPortWarning(status) ? styles.warning : "secondary"}`}
          title={portChangeExplanation(status) ?? undefined}
        >
          {statusSummary(status)}
        </span>
        {status.run && <RunTime run={status.run} />}
        {(status.state === "starting" || status.state === "running") && status.run && !status.run.endedAt && (
          <AppStatsButton app={app} index={index} />
        )}
      </>
    ) : (
      <>
        <AppDots active={view.apps.map((a) => isActive(appStatus(view, a.id).state))} />
        <span className={styles.title}>All apps</span>
        <span className={`${styles.summary} secondary`}>
          {view.apps.filter((a) => isActive(appStatus(view, a.id).state)).length} of {view.apps.length} running
        </span>
      </>
    );

  return (
    <section className={styles.pane} aria-label={`${app?.key ?? "All apps"} log`} data-column="detail">
      <LogHeader
        filter={filter}
        onFilter={setFilter}
        filterField={filterField}
        onCopy={() => void copyLog(buffer, filter, linePrefixes)}
        onClear={() => void clearLogs()}
      >
        {header}
      </LogHeader>
      <div className={styles.body}>
        {app && status?.state === "failed" && status.run && status.run.id !== hiddenBannerRunId && (
          <FailedBanner
            app={app}
            run={status.run}
            failureMessage={status.failureMessage}
            buffer={buffer}
            onHide={() => setHiddenBannerRunId(status.run!.id)}
          />
        )}
        <div className={styles.log}>
          <LogView
            buffer={buffer}
            prefixes={linePrefixes}
            label={`${app?.key ?? "All apps"} output`}
            filter={filter}
            rowHeight={logRowHeight(settings)}
          />
          {(app ? !status?.run : buffer.lines.length === 0) && (
            <div className={styles.empty}>
              <p className="secondary">No output yet.</p>
              {app && status?.state === "stopped" && (
                <>
                  <button className="button accent" title="Start" onClick={() => void start(app.id, null)}>
                    <PlayIcon size={11} />
                    Start {app.key}
                  </button>
                  <KeyTip before="or press" keys={shortcutLabel(SHORTCUTS.startOrRestart)} />
                </>
              )}
              {!app && view.apps.length > 0 && !isAnyActive && (
                <>
                  <p className="secondary">Every app’s output shows here, each line marked with its app.</p>
                  <button className="button accent" title="Start All" onClick={() => void startAll()}>
                    <PlayIcon size={11} />
                    Start All
                  </button>
                  <KeyTip before="or press" keys={shortcutLabel(SHORTCUTS.startAll)} />
                </>
              )}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}

type HeaderProps = {
  children: ReactNode;
  filter: string;
  onFilter: (filter: string) => void;
  filterField: React.RefObject<HTMLInputElement | null>;
  onCopy: () => void;
  onClear?: () => void;
};

function LogHeader({ children, filter, onFilter, filterField, onCopy, onClear }: HeaderProps) {
  const [isFocused, setIsFocused] = useState(false);
  return (
    <header className={styles.header}>
      {children}
      <span className={styles.spacer} />
      <label className={styles.filter} title={`Show only lines containing this text (${FIND})`}>
        <FilterIcon size={11} />
        <input
          ref={filterField}
          type="search"
          placeholder="Filter"
          aria-label="Filter log"
          value={filter}
          spellCheck={false}
          onFocus={() => setIsFocused(true)}
          onBlur={() => setIsFocused(false)}
          onChange={(event) => onFilter(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") onFilter("");
          }}
        />
        {filter ? (
          <button className={styles.clear} aria-label="Clear Filter" onClick={() => onFilter("")}>
            <ClearIcon size={12} />
          </button>
        ) : (
          !isFocused && <span className="keyHint">{FIND}</span>
        )}
      </label>
      <Menu
        label="More log actions"
        items={[{ label: "Copy Log", onSelect: onCopy }, ...(onClear ? [{ label: "Clear Log", onSelect: onClear }] : [])]}
      />
    </header>
  );
}

function RunTime({ run }: { run: Run }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  const startedAt = run.startedAt.secs_since_epoch * 1000;
  const ended = run.endedAt ? new Date(run.endedAt.secs_since_epoch * 1000) : null;
  const help = `Started ${new Date(startedAt).toLocaleString()}${ended ? `, ended ${ended.toLocaleTimeString()}` : ""}`;
  return (
    <span className={`${styles.runTime} secondary`} title={help}>
      · {ended ? ended.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : upFor(now - startedAt)}
    </span>
  );
}

export function upFor(milliseconds: number): string {
  const minutes = Math.floor(Math.max(0, milliseconds) / 60_000);
  if (minutes < 1) return "just now";
  const [days, hours] = [Math.floor(minutes / 1440), Math.floor((minutes % 1440) / 60)];
  if (days > 0) return hours > 0 ? `${days}d ${hours}h` : `${days}d`;
  if (hours > 0) return minutes % 60 > 0 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  return `${minutes}m`;
}

async function copyLog(buffer: LogBuffer, filter: string, linePrefixes?: ReadonlyMap<Id, LogPrefix>) {
  const text = buffer.lines
    .map((line) => ({ line, prefix: line.appId ? linePrefixes?.get(line.appId)?.text : undefined }))
    .filter(({ line, prefix }) => lineMatches(line, filter, prefix))
    .map(({ line, prefix }) => (prefix ? `${prefix} ${lineText(line)}` : lineText(line)))
    .join("\n");
  await navigator.clipboard.writeText(text);
}

/** Each App's Key, padded to the longest, in its colour. */
export function prefixes(view: CoreView): Map<Id, LogPrefix> {
  const width = Math.max(0, ...view.apps.map((app) => app.key.length));
  return new Map(
    view.apps.map((app, index) => [app.id, { text: app.key.padEnd(width), color: appColor(index) }]),
  );
}
