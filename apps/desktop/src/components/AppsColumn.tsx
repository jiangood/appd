import { type CSSProperties, useId, useState } from "react";
import { openFolder, restart, start, startAll, stop, stopAll } from "../actions";
import type { App, Folder, StatusView } from "../bindings";
import { type CoreView, appStatus } from "../core";
import { exportConfig, importConfig, requestRemoveApp, setActiveProfile } from "../editors";
import { SHORTCUTS, shortcutLabel } from "../keyboard";
import type { AppSelection } from "../selection";
import {
  appRowLabel,
  formatList,
  isActive,
  isManual,
  isStoppable,
  isWarning,
  rowSummary,
  rowSummaryHelp,
} from "../status";
import { showSheet } from "../ui";
import { AppDots } from "./AppDots";
import { EmptyState } from "./EmptyState";
import { GaugeIcon, LayersIcon, PlayIcon, PlusIcon, StopIcon, TerminalIcon } from "./Icons";
import { Menu, type MenuItem, useContextMenu } from "./Menu";
import { ShortcutBadge } from "./ShortcutBadge";
import { StateGlyph } from "./StateGlyph";
import { AppsStats } from "./Stats";
import styles from "./AppsColumn.module.css";

type Props = {
  view: CoreView;
  selection: AppSelection;
  onSelect: (selection: AppSelection) => void;
};

/** Every App with its state and actions, the combined stream on top. */
export function AppsColumn({ view, selection, onSelect }: Props) {
  const apps = view.apps;
  const statuses = apps.map((app) => appStatus(view, app.id));
  const active = statuses.map((status) => isActive(status.state));
  const listId = useId();
  if (apps.length === 0) {
    return (
      <section className={styles.column} aria-label="Apps" data-column="list">
        <EmptyState icon={<TerminalIcon size={40} />} title="No Apps" description="Add an App with a command line, or detect Apps from a folder.">
          <>
            <button className="button accent" onClick={() => showSheet({ kind: "addApp" })}>
              Add App…
            </button>
            <button className="button" onClick={() => showSheet({ kind: "detectApps" })}>
              Detect from Folder…
            </button>
          </>
        </EmptyState>
      </section>
    );
  }
  const activeCount = active.filter(Boolean).length;
  const failedCount = statuses.filter((status) => status.state === "failed").length;
  const optionId = (key: string) => `${listId}-${key}`;
  const selectedKey =
    selection.kind === "all"
      ? "all"
      : selection.kind === "app" && apps.some((app) => app.id === selection.appId)
        ? selection.appId
        : null;
  return (
    <section className={styles.column} aria-label="Apps" data-column="list">
      <ul
        className={styles.list}
        role="listbox"
        aria-label="Apps"
        aria-activedescendant={selectedKey ? optionId(selectedKey) : undefined}
        tabIndex={0}
      >
        <li
          id={optionId("all")}
          className={`${styles.row} selectable`}
          role="option"
          aria-selected={selection.kind === "all"}
          aria-label={`All apps, ${activeCount} of ${apps.length} running${failedCount > 0 ? `, ${failedCount} failed` : ""}`}
          onClick={() => onSelect({ kind: "all" })}
        >
          <div className={styles.line}>
            <AppDots active={active} />
            <span className={styles.name}>All apps</span>
            <span className={`${styles.summary} secondary`}>
              {activeCount} of {statuses.length}
            </span>
            {failedCount > 0 && <span className={`${styles.summaryEnd} ${styles.failed}`}>{failedCount} failed</span>}
          </div>
        </li>
        {apps.map((app, index) => (
          <AppRow
            key={app.id}
            app={app}
            apps={apps}
            status={statuses[index]}
            index={index}
            id={optionId(app.id)}
            isSelected={selection.kind === "app" && selection.appId === app.id}
            onSelect={() => onSelect({ kind: "app", appId: app.id })}
          />
        ))}
      </ul>
      <button className={`${styles.addAppButton} secondary`} onClick={() => showSheet({ kind: "addApp" })}>
        <PlusIcon size={11} />
        <span className={styles.addAppButtonTitle}>Add App</span>
        <span className="keyHint">{shortcutLabel(SHORTCUTS.newApp)}</span>
      </button>
    </section>
  );
}

/** The Apps toolbar actions: Start All, Stop All, Stats, Environment, Add. */
export function AppsActions({ view }: { view: CoreView }) {
  const anyStoppable = view.apps.some((app) => isStoppable(appStatus(view, app.id).state));
  const [showsStats, setShowsStats] = useState(false);
  const active = view.profiles.find((profile) => profile.id === view.activeProfileID);
  return (
    <>
      <button
        className="button accent"
        disabled={view.apps.length === 0}
        title={`Start every app except Manual ones (${shortcutLabel(SHORTCUTS.startAll)})`}
        onClick={() => void startAll()}
      >
        <PlayIcon size={11} />
        Start All
      </button>
      <button
        className="button"
        disabled={!anyStoppable}
        title={`Stop All (${shortcutLabel(SHORTCUTS.stopAll)})`}
        onClick={() => void stopAll()}
      >
        <StopIcon size={11} />
        Stop All
      </button>
      <span className={styles.statsAnchor}>
        <button
          className="button"
          aria-label="Stats of all apps"
          aria-expanded={showsStats}
          title="CPU and memory of running apps"
          onClick={() => setShowsStats(!showsStats)}
        >
          <GaugeIcon size={11} />
          Stats
        </button>
        {showsStats && <AppsStats view={view} onClose={() => setShowsStats(false)} />}
      </span>
      <Menu
        label="Environment profile"
        button={{
          className: "button",
          content: (
            <>
              <LayersIcon size={12} />
              {active?.name ?? "No Profile"}
            </>
          ),
        }}
        items={[
          { label: "No Profile", isChecked: !active, onSelect: () => void setActiveProfile(null) },
          ...view.profiles.map((profile) => ({
            label: profile.name,
            isChecked: profile.id === active?.id,
            onSelect: () => void setActiveProfile(profile.id),
          })),
          "separator",
          { label: "Edit Environment…", onSelect: () => showSheet({ kind: "environment" }) },
        ]}
      />
      <Menu
        label="More actions"
        items={[
          { label: "Add App…", onSelect: () => showSheet({ kind: "addApp" }) },
          { label: "Detect from Folder…", onSelect: () => showSheet({ kind: "detectApps" }) },
          { label: "Edit Environment…", onSelect: () => showSheet({ kind: "environment" }) },
          "separator",
          { label: "Export Configuration…", onSelect: () => void exportConfig() },
          { label: "Import Configuration…", onSelect: () => void importConfig() },
        ]}
      />
    </>
  );
}

type RowProps = {
  app: App;
  apps: App[];
  status: StatusView;
  index: number;
  id: string;
  isSelected: boolean;
  onSelect: () => void;
};

function AppRow({ app, apps, status, index, id, isSelected, onSelect }: RowProps) {
  const state = status.state;
  const active = isActive(state);
  const port = active ? (status.run?.port ?? app.port) : app.port;
  const summary = rowSummary(app, status, apps);
  const summaryClass = state === "failed" ? styles.failed : isWarning(status) ? styles.warning : "secondary";
  const edit = () => showSheet({ kind: "editApp", appId: app.id });
  const context = useContextMenu(`${app.key} actions`, () => [
    ...stateMenuItems(app, status),
    "separator",
    { label: "Edit App…", onSelect: edit },
    "separator",
    ...folderMenuItems({ kind: "app", appId: app.id }),
    "separator",
    { label: "Remove App…", isDestructive: true, onSelect: () => void requestRemoveApp(app.id) },
  ]);
  return (
    <li
      id={id}
      className={`${styles.row} selectable ${isManual(app, status) ? styles.manual : ""}`}
      role="option"
      aria-selected={isSelected}
      aria-label={appRowLabel(app, status, apps, port)}
      onClick={onSelect}
      onDoubleClick={edit}
      onContextMenu={context.onContextMenu}
      style={{ "--app": appColor(index) } as CSSProperties}
    >
      <div className={styles.line}>
        <StateGlyph state={state} />
        <span className={styles.name}>{app.key}</span>
        {port != null && <span className="portPill">:{port}</span>}
        <span className={`${styles.summary} ${summaryClass}`} title={rowSummaryHelp(app, status)}>
          {summary}
        </span>
      </div>
      <div className={`${styles.command} mono secondary`}>{app.commandLine}</div>
      {isSelected && <AppActions app={app} status={status} />}
      <ShortcutBadge kind="apps" index={index} />
      {context.menu}
    </li>
  );
}

function AppActions({ app, status }: { app: App; status: StatusView }) {
  const act = (action: () => Promise<void>) => (event: React.MouseEvent) => {
    event.stopPropagation();
    void action();
  };
  if (status.state === "starting" || status.state === "running") {
    return (
      <div className={styles.actions}>
        <button
          className="button compact prominent"
          title={`Restart (${shortcutLabel(SHORTCUTS.startOrRestart)})`}
          aria-label={`Restart ${app.key}`}
          onClick={act(() => restart(app.id))}
        >
          Restart
        </button>
        <button
          className="button compact"
          title={`Stop (${shortcutLabel(SHORTCUTS.stop)})`}
          aria-label={`Stop ${app.key}`}
          onClick={act(() => stop(app.id))}
        >
          Stop
        </button>
      </div>
    );
  }
  if (status.state === "stopping") {
    return (
      <div className={styles.actions}>
        <span className="secondary">Stopping…</span>
      </div>
    );
  }
  return (
    <div className={styles.actions}>
      <button
        className="button compact prominent"
        title={`Start (${shortcutLabel(SHORTCUTS.startOrRestart)})`}
        aria-label={`Start ${app.key}`}
        onClick={act(() => start(app.id, null))}
      >
        Start
      </button>
      {status.state === "failed" && (
        <button
          className="button compact"
          title={`Mark Stopped, keeping the log (${shortcutLabel(SHORTCUTS.stop)})`}
          aria-label={`Dismiss ${app.key}`}
          onClick={act(() => stop(app.id))}
        >
          Dismiss
        </button>
      )}
      <button
        className="button compact"
        title="Edit App"
        aria-label={`Edit ${app.key}…`}
        onClick={act(async () => showSheet({ kind: "editApp", appId: app.id }))}
      >
        Edit…
      </button>
    </div>
  );
}

function stateMenuItems(app: App, status: StatusView): MenuItem[] {
  switch (status.state) {
    case "starting":
    case "running":
      return [
        { label: "Restart", onSelect: () => void restart(app.id) },
        { label: "Stop", onSelect: () => void stop(app.id) },
      ];
    case "stopping":
      return [];
    default:
      return [
        { label: "Start", onSelect: () => void start(app.id, null) },
        ...(status.state === "failed" ? [{ label: "Dismiss", onSelect: () => void stop(app.id) }] : []),
      ];
  }
}

export function folderMenuItems(folder: Folder): MenuItem[] {
  return [
    { label: "Open in File Manager", onSelect: () => void openFolder(folder, "fileManager") },
    { label: "Open in Terminal", onSelect: () => void openFolder(folder, "terminal") },
  ];
}

/** An App's colour, by its position in the list. */
export function appColor(index: number): string {
  return `var(--app-${index % 8})`;
}

export { formatList };
