import { type CSSProperties, useId, useState } from "react";
import { openFolder, openUrl, restart, start, startAll, stop, stopAll } from "../actions";
import type { Folder, Project, Service, StatusView } from "../bindings";
import { exportProject, requestRemoveService, setActiveProfile, setFavorite } from "../editors";
import { type CoreView, serviceStatus } from "../core";
import type { ServiceSelection } from "../selection";
import { isActive, isManual, isStoppable, isWarning, projectServicesSummary, rowSummary, rowSummaryHelp, serviceRowLabel } from "../status";
import { SHORTCUTS, shortcutLabel } from "../keyboard";
import { SERVICE_CONCEPT } from "../concepts";
import { useMonitoring } from "../monitoring";
import { showAlert, showSheet } from "../ui";
import { EmptyState } from "./EmptyState";
import { ArrowUpRightIcon, LayersIcon, PlayIcon, PlusIcon, StopIcon, TerminalIcon } from "./Icons";
import { Menu, type MenuItem, useContextMenu } from "./Menu";
import { ServiceDots } from "./ServiceDots";
import { ShortcutBadge } from "./ShortcutBadge";
import { StateGlyph } from "./StateGlyph";
import { formatCpu, formatMemory, ProjectStats, type StatsHistory, useRunStats } from "./Stats";
import styles from "./ServicesColumn.module.css";

type Props = {
  project: Project;
  view: CoreView;
  selection: ServiceSelection;
  onSelect: (selection: ServiceSelection) => void;
};

/** The selected Project's Services with their state and actions, the combined stream on top. */
export function ServicesColumn({ project, view, selection, onSelect }: Props) {
  const isMonitoring = useMonitoring();
  const statuses = project.services.map((service) => serviceStatus(view, service.id));
  const active = statuses.map((status) => isActive(status.state));
  const activeServiceIds = project.services.flatMap((service, index) => (active[index] ? [service.id] : []));
  const histories = useRunStats(isMonitoring ? activeServiceIds : []);
  // Orca follows the selected row, as focus stays on the list.
  const listId = useId();
  if (project.services.length === 0) {
    return (
      <section className={styles.column} aria-label={`${project.name} services`} data-column="list">
        <EmptyState
          icon={<TerminalIcon size={40} />}
          title="No Services"
          description={SERVICE_CONCEPT}
        >
          <>
            <button
              className="button accent"
              onClick={() => showSheet({ kind: "detectServices", projectId: project.id })}
            >
              Detect Services…
            </button>
            <button className="button" onClick={() => showSheet({ kind: "addService", projectId: project.id })}>
              Add Service…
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
      : selection.kind === "service" && project.services.some((service) => service.id === selection.serviceId)
        ? selection.serviceId
        : null;
  return (
    <section className={styles.column} aria-label={`${project.name} services`} data-column="list">
      <ul
        className={styles.list}
        role="listbox"
        aria-label="Services"
        aria-activedescendant={selectedKey ? optionId(selectedKey) : undefined}
        tabIndex={0}
      >
        <li
          id={optionId("all")}
          className={`${styles.row} selectable`}
          role="option"
          aria-selected={selection.kind === "all"}
          aria-label={`All services, ${projectServicesSummary(project, statuses.map((status) => status.state))}`}
          onClick={() => onSelect({ kind: "all" })}
        >
          <div className={styles.line}>
            <ServiceDots active={active} />
            <span className={styles.name}>All services</span>
            <span className={`${styles.summary} secondary`}>
              {activeCount} of {statuses.length}
            </span>
            {failedCount > 0 && <span className={`${styles.summaryEnd} ${styles.failed}`}>{failedCount} failed</span>}
          </div>
        </li>
        {project.services.map((service, index) => (
          <ServiceRow
            key={service.id}
            project={project}
            service={service}
            status={statuses[index]}
            index={index}
            id={optionId(service.id)}
            isSelected={selection.kind === "service" && selection.serviceId === service.id}
            isMonitoring={isMonitoring}
            history={histories.get(service.id)}
            onSelect={() => onSelect({ kind: "service", serviceId: service.id })}
          />
        ))}
      </ul>
      <button
        className={`${styles.addService} secondary`}
        onClick={() => showSheet({ kind: "addService", projectId: project.id })}
      >
        <PlusIcon size={11} />
        <span className={styles.addServiceTitle}>Add Service</span>
        <span className="keyHint">{shortcutLabel(SHORTCUTS.newService)}</span>
      </button>
    </section>
  );
}

/**
 * The selected Project's toolbar actions: its Environment Profile once it
 * has one, Start All, Stop All, and the rest in `⋯`.
 */
export function ProjectActions({ project, view }: { project: Project; view: CoreView }) {
  const anyStoppable = project.services.some((service) => isStoppable(serviceStatus(view, service.id).state));
  const [showsStats, setShowsStats] = useState(false);
  return (
    <>
      {(project.profiles ?? []).length > 0 && <ProfileMenu project={project} />}
      <button
        className="button accent"
        disabled={project.services.length === 0}
        title={`Start every service except Manual ones (${shortcutLabel(SHORTCUTS.startAll)})`}
        onClick={() => void startAll(project.id)}
      >
        <PlayIcon size={11} />
        Start All
      </button>
      <button
        className="button"
        disabled={!anyStoppable}
        title={`Stop All (${shortcutLabel(SHORTCUTS.stopAll)})`}
        onClick={() => void stopAll(project.id)}
      >
        <StopIcon size={11} />
        Stop All
      </button>
      <span className={styles.statsAnchor}>
        <Menu
          label={`More actions for ${project.name}`}
          items={[{ label: "Stats…", onSelect: () => setShowsStats(true) }, "separator", ...projectMenuItems(project, true)]}
        />
        {showsStats && <ProjectStats project={project} view={view} onClose={() => setShowsStats(false)} />}
      </span>
    </>
  );
}

/** Switches the active Environment Profile; opens the Environment editor. */
function ProfileMenu({ project }: { project: Project }) {
  const profiles = project.profiles ?? [];
  const active = profiles.find((profile) => profile.id === project.activeProfileID);
  return (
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
        {
          label: "No Profile",
          isChecked: !active,
          onSelect: () => void setActiveProfile(project.id, null),
        },
        ...profiles.map((profile) => ({
          label: profile.name,
          isChecked: profile.id === active?.id,
          onSelect: () => void setActiveProfile(project.id, profile.id),
        })),
        "separator",
        {
          label: "Edit Environment…",
          onSelect: () => showSheet({ kind: "environment", projectId: project.id }),
        },
      ]}
    />
  );
}

/**
 * A Project's actions, in the toolbar's `⋯` (with Detect Services…) and the
 * sidebar's context menu.
 */
export function projectMenuItems(project: Project, withDetect = false): MenuItem[] {
  const projectId = project.id;
  return [
    { label: "Edit Project…", onSelect: () => showSheet({ kind: "editProject", projectId }) },
    { label: "Edit Environment…", onSelect: () => showSheet({ kind: "environment", projectId }) },
    ...(withDetect ? [{ label: "Detect Services…", onSelect: () => showSheet({ kind: "detectServices", projectId }) }] : []),
    {
      label: project.isFavorite ? "Unfavorite" : "Favorite",
      onSelect: () => void setFavorite(project, !project.isFavorite),
    },
    { label: "Export Project…", onSelect: () => void exportProject(projectId) },
    "separator",
    ...folderMenuItems({ kind: "project", projectId }),
    "separator",
    { label: "Remove Project…", isDestructive: true, onSelect: () => showAlert({ kind: "removeProject", projectId }) },
  ];
}

type RowProps = {
  project: Project;
  service: Service;
  status: StatusView;
  index: number;
  id: string;
  isSelected: boolean;
  isMonitoring: boolean;
  history?: StatsHistory;
  onSelect: () => void;
};

/** A Service: a rail in its colour, its state, name and Port, its command, and, while selected, its actions. */
function ServiceRow({ project, service, status, index, id, isSelected, isMonitoring, history, onSelect }: RowProps) {
  const state = status.state;
  const active = isActive(state);
  // The active Run's port, which may have moved, else the Service's Port.
  const port = active ? (status.run?.port ?? service.port) : service.port;
  const latest = history?.samples.at(-1);
  const cpu = formatCpu(latest?.cpuPercent);
  const memory = latest ? formatMemory(latest.memoryBytes) : "–";
  const metricsLabel = isMonitoring ? (active ? `CPU ${cpu}, memory ${memory}` : "Not running") : undefined;
  const summary = rowSummary(project, service, status);
  const summaryClass = state === "failed" ? styles.failed : isWarning(status) ? styles.warning : "secondary";
  const edit = () => showSheet({ kind: "editService", serviceId: service.id });
  const context = useContextMenu(`${service.name} actions`, () => [
    ...stateMenuItems(service, status),
    "separator",
    { label: "Edit Service…", onSelect: edit },
    "separator",
    ...folderMenuItems({ kind: "service", serviceId: service.id }),
    "separator",
    { label: "Remove Service…", isDestructive: true, onSelect: () => void requestRemoveService(service.id) },
  ]);
  return (
    <li
      id={id}
      className={`${styles.row} selectable ${isManual(service, status) ? styles.manual : ""}`}
      role="option"
      aria-selected={isSelected}
      aria-label={serviceRowLabel(project, service, status, port, metricsLabel)}
      onClick={onSelect}
      onDoubleClick={edit}
      onContextMenu={context.onContextMenu}
      style={{ "--service": serviceColor(index) } as CSSProperties}
    >
      <div className={styles.line}>
        <StateGlyph state={state} />
        <span className={styles.name}>{service.name}</span>
        {port != null && <span className="portPill">:{port}</span>}
        <span className={`${styles.summary} ${summaryClass}`} title={rowSummaryHelp(service, status)}>
          {summary}
        </span>
      </div>
      <div className={`${styles.command} mono secondary`}>{service.commandLine}</div>
      {isMonitoring && (
        <div className={styles.metrics}>
          {active ? (
            <>
              <span>
                CPU <span className={`${styles.metricValue} ${styles.cpu}`}>{cpu}</span>
              </span>
              <span className={styles.separator} aria-hidden="true">
                ·
              </span>
              <span>
                Memory <span className={`${styles.metricValue} ${styles.memory}`}>{memory}</span>
              </span>
            </>
          ) : (
            <span className={styles.inactive}>Not running</span>
          )}
        </div>
      )}
      {isSelected && <ServiceActions service={service} status={status} />}
      <ShortcutBadge kind="services" index={index} />
      {context.menu}
    </li>
  );
}

/** Open (or Restart) and Stop while live, Start (and Dismiss when Failed) otherwise; the main one tinted. */
function ServiceActions({ service, status }: { service: Service; status: StatusView }) {
  const act = (action: () => Promise<void>) => (event: React.MouseEvent) => {
    event.stopPropagation();
    void action();
  };
  const url = status.urlToOpen;
  if (status.state === "starting" || status.state === "running") {
    return (
      <div className={styles.actions}>
        {url && (
          <button
            className="button compact prominent"
            title={`Open ${url} (${shortcutLabel(SHORTCUTS.openUrl)})`}
            aria-label={`Open ${service.name} in Browser`}
            onClick={act(() => openUrl(service.id))}
          >
            Open <ArrowUpRightIcon size={9} />
          </button>
        )}
        <button
          className={`button compact ${url ? "" : "prominent"}`}
          title={`Restart (${shortcutLabel(SHORTCUTS.startOrRestart)})`}
          aria-label={`Restart ${service.name}`}
          onClick={act(() => restart(service.id))}
        >
          Restart
        </button>
        <button
          className="button compact"
          title={`Stop (${shortcutLabel(SHORTCUTS.stop)})`}
          aria-label={`Stop ${service.name}`}
          onClick={act(() => stop(service.id))}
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
        aria-label={`Start ${service.name}`}
        onClick={act(() => start(service.id, null))}
      >
        Start
      </button>
      {status.state === "failed" && (
        <button
          className="button compact"
          title={`Mark Stopped, keeping the log (${shortcutLabel(SHORTCUTS.stop)})`}
          aria-label={`Dismiss ${service.name}`}
          onClick={act(() => stop(service.id))}
        >
          Dismiss
        </button>
      )}
      <button
        className="button compact"
        title="Edit Service"
        aria-label={`Edit ${service.name}…`}
        onClick={act(async () => showSheet({ kind: "editService", serviceId: service.id }))}
      >
        Edit…
      </button>
    </div>
  );
}

/** What a Service's context menu offers for its state, like its buttons. */
function stateMenuItems(service: Service, status: StatusView): MenuItem[] {
  switch (status.state) {
    case "starting":
    case "running":
      return [
        ...(status.urlToOpen ? [{ label: "Open in Browser", onSelect: () => void openUrl(service.id) }] : []),
        { label: "Restart", onSelect: () => void restart(service.id) },
        { label: "Stop", onSelect: () => void stop(service.id) },
      ];
    case "stopping":
      return [];
    default:
      return [
        { label: "Start", onSelect: () => void start(service.id, null) },
        ...(status.state === "failed" ? [{ label: "Dismiss", onSelect: () => void stop(service.id) }] : []),
      ];
  }
}

/** Open the folder in the file manager or a terminal. */
export function folderMenuItems(folder: Folder): MenuItem[] {
  return [
    { label: "Open in File Manager", onSelect: () => void openFolder(folder, "fileManager") },
    { label: "Open in Terminal", onSelect: () => void openFolder(folder, "terminal") },
  ];
}

/** A Service's colour, by its position in the Project. */
export function serviceColor(index: number): string {
  return `var(--service-${index % 8})`;
}
