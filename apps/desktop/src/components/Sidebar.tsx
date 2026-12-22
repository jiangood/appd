import { useId, useState } from "react";
import type { Project } from "../bindings";
import { type CoreView, serviceState } from "../core";
import type { SidebarSelection } from "../selection";
import { importProject } from "../editors";
import { saveSettings, useSettings } from "../settings";
import { isActive, projectServicesSummary } from "../status";
import { showSheet } from "../ui";
import { ChevronIcon, ClearIcon, DesktopIcon, FolderIcon, GlobeIcon, PlusIcon, SearchIcon } from "./Icons";
import { Menu, useContextMenu } from "./Menu";
import { projectMenuItems } from "./ServicesColumn";
import { ShortcutBadge } from "./ShortcutBadge";
import { StateGlyph } from "./StateGlyph";
import styles from "./Sidebar.module.css";

type Props = {
  view: CoreView;
  selection: SidebarSelection | null;
  onSelect: (selection: SidebarSelection) => void;
};

/**
 * The wordmark and project search, Ports and the Projects, and how many
 * Services run.
 */
export function Sidebar({ view, selection, onSelect }: Props) {
  const isRemote = useSettings().activeServer !== null;
  const [search, setSearch] = useState("");
  const query = search.trim().toLowerCase();
  const matching = (projects: Project[]) =>
    query ? projects.filter((p) => p.name.toLowerCase().includes(query)) : projects;
  const projects = matching(view.projects);
  const running = [...view.statuses.values()].filter((status) => isActive(status.state)).length;
  // Orca follows the selected row, as focus stays on the list.
  const listId = useId();
  const optionId = (key: string) => `${listId}-${key}`;
  const selectedKey =
    selection?.kind === "ports"
      ? "ports"
      : selection?.kind === "files" && isRemote
        ? "files"
        : selection?.kind === "project" && projects.some((project) => project.id === selection.projectId)
          ? selection.projectId
          : null;

  return (
    <nav className={styles.sidebar} aria-label="Sidebar" data-column="sidebar">
      <header className={styles.header}>
        <span className={styles.wordmark} aria-label="appd">
          appd<span className={styles.colon}>:</span>
        </span>
        <ServerPicker />
        <div className={styles.searchRow}>
          <label className={styles.search}>
            <SearchIcon size={12} />
            <input
              type="search"
              placeholder="Search projects"
              aria-label="Search projects"
              value={search}
              spellCheck={false}
              onChange={(event) => setSearch(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") setSearch("");
                // ↩ opens the first match.
                if (event.key === "Enter" && projects[0]) onSelect({ kind: "project", projectId: projects[0].id });
              }}
            />
            {search && (
              <button className={styles.clear} aria-label="Clear Search" onClick={() => setSearch("")}>
                <ClearIcon size={13} />
              </button>
            )}
          </label>
          <Menu
            label="Add Project"
            button={{ className: "iconButton", content: <PlusIcon size={14} /> }}
            items={[
              { label: "New Project…", onSelect: () => showSheet({ kind: "addProject" }) },
              { label: "Import Project…", onSelect: () => void importProject() },
            ]}
          />
        </div>
      </header>
      <ul
        className={styles.list}
        role="listbox"
        aria-label="Projects and Ports"
        aria-activedescendant={selectedKey ? optionId(selectedKey) : undefined}
        tabIndex={0}
      >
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
        {isRemote && (
          <li
            id={optionId("files")}
            className={`${styles.row} selectable`}
            role="option"
            aria-selected={selection?.kind === "files"}
            aria-label="Files"
            onClick={() => onSelect({ kind: "files" })}
          >
            <FolderIcon className={styles.portsIcon} size={14} />
            <span className={styles.name}>Files</span>
          </li>
        )}
        <li className={styles.heading} role="presentation">
          Projects
        </li>
        {projects.map((project) => (
          <ProjectRow
            key={project.id}
            project={project}
            view={view}
            index={view.projects.indexOf(project)}
            id={optionId(project.id)}
            isSelected={selection?.kind === "project" && selection.projectId === project.id}
            onSelect={() => onSelect({ kind: "project", projectId: project.id })}
          />
        ))}
        {projects.length === 0 && query && (
          <li className={`${styles.note} secondary`} role="presentation">
            No projects match “{search.trim()}”.
          </li>
        )}
      </ul>
      {running > 0 && (
        <footer className={styles.footer}>
          <span className={`${styles.running} mono secondary`}>{running} running</span>
        </footer>
      )}
    </nav>
  );
}

/** Switches between this computer and saved appd servers. */
function ServerPicker() {
  const settings = useSettings();
  const active = settings.servers.find((server) => server.id === settings.activeServer);
  const currentName = active?.name ?? "This Computer";
  const switchTo = async (id: string | null) => {
    if (id === settings.activeServer) return;
    const ok = await saveSettings({ activeServer: id });
    if (ok) window.location.reload();
  };
  return (
    <div className={styles.serverRow}>
      <Menu
        label={`Server: ${currentName}`}
        align="left"
        button={{
          className: styles.serverPicker,
          content: (
            <>
              {active ? <GlobeIcon size={12} /> : <DesktopIcon size={12} />}
              <span className={styles.serverName}>{currentName}</span>
              <ChevronIcon size={8} className={styles.serverChevron} />
            </>
          ),
        }}
        items={[
          {
            label: "This Computer",
            isChecked: settings.activeServer === null,
            onSelect: () => void switchTo(null),
          },
          ...settings.servers.map((server) => ({
            label: `${server.name} (${server.host}:${server.port})`,
            isChecked: server.id === settings.activeServer,
            onSelect: () => void switchTo(server.id),
          })),
          "separator" as const,
          { label: "Add Server…", onSelect: () => showSheet({ kind: "addServer" }) },
        ]}
      />
    </div>
  );
}

type ProjectRowProps = {
  project: Project;
  view: CoreView;
  /** Its place among this computer's Projects, for its shortcut. */
  index?: number;
  id: string;
  isSelected: boolean;
  onSelect: () => void;
};

function ProjectRow({ project, view, index, id, isSelected, onSelect }: ProjectRowProps) {
  const state = view.projectStates.get(project.id) ?? null;
  const context = useContextMenu(`${project.name} actions`, () => projectMenuItems(project));
  return (
    <li
      id={id}
      className={`${styles.row} selectable`}
      role="option"
      aria-selected={isSelected}
      aria-label={`${project.name}, ${projectServicesSummary(
        project,
        project.services.map((service) => serviceState(view, service.id)),
      )}`}
      onClick={onSelect}
      onContextMenu={context.onContextMenu}
    >
      <StateGlyph state={state} />
      <span className={styles.name}>{project.name}</span>
      {index !== undefined && <ShortcutBadge kind="projects" index={index} />}
      {context.menu}
    </li>
  );
}
