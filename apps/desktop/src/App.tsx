import { useEffect, useMemo, useState } from "react";
import { askAboutFoundOrphans, runLaunchChecks } from "./actions";
import { commands, events, type Reveal } from "./bindings";
import { Alerts } from "./components/Alerts";
import { Announcer } from "./components/Announcer";
import { CommandPalette } from "./components/CommandPalette";
import { EmptyState, KeyTip } from "./components/EmptyState";
import { FilesView } from "./components/FilesView";
import { Sheets } from "./components/Sheets";
import { FolderIcon, LinesIcon } from "./components/Icons";
import { LogPane } from "./components/LogPane";
import { PortsView } from "./components/PortsView";
import { ProjectActions, ServicesColumn } from "./components/ServicesColumn";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { importProject } from "./editors";
import { SHORTCUTS, serviceShortcut, shortcutLabel } from "./keyboard";
import { loadHome } from "./paths";
import { onPerfMeasurement, runPerfMeasurement } from "./perf";
import { allServices, noService, type ServiceSelection, type SidebarSelection } from "./selection";
import { PROJECT_CONCEPT } from "./concepts";
import { loadSettings, saveSettings, useSettings } from "./settings";
import type { CoreView } from "./core";
import type { Navigator } from "./palette";
import { useWindowShortcuts } from "./shortcuts";
import { startCore, useCore } from "./store";
import { showSheet, useUi } from "./ui";

let started: Promise<void> | null = null;

/**
 * Subscribes to the core, then asks the launch questions: once per window, though effects may run twice.
 */
function start(): Promise<void> {
  started ??= Promise.all([
    loadSettings(),
    loadHome(),
    startCore(),
  ]).then(async () => {
    void events.orphansFound.listen(() => void askAboutFoundOrphans());
    await runLaunchChecks();
    await runPerfMeasurement();
  });
  return started;
}

export function App() {
  const core = useCore();
  const settings = useSettings();

  useEffect(() => {
    void start();
  }, []);

  if (core.phase === "loading") return null;
  if (core.phase === "failed") {
    const isRemote = settings.activeServer !== null;
    const useThisComputer = async () => {
      if (await saveSettings({ activeServer: null })) window.location.reload();
    };
    return (
      <main className="failed" role="alert">
        <EmptyState
          icon={<FolderIcon size={40} />}
          title={isRemote ? "Couldn’t connect to the server" : "appd couldn’t open its data"}
          description={core.message}
        >
          {isRemote && (
            <button className="button" onClick={() => void useThisComputer()}>
              Use This Computer
            </button>
          )}
        </EmptyState>
      </main>
    );
  }

  return <MainWindow view={core.view} />;
}

/** Sidebar → Services (or Ports) → log, the sheets and alerts over them, and the keyboard. */
function MainWindow({ view }: { view: CoreView }) {
  const [sidebarSelection, setSidebarSelection] = useState<SidebarSelection | null>(null);
  const [selection, setSelection] = useState<ServiceSelection>(noService);
  const { isPaletteOpen, sheet, alerts } = useUi();
  // Under a sheet, an alert or the palette, the window behind can't be reached, by screen readers either.
  const isBehindModal = isPaletteOpen || sheet !== null || alerts.length > 0;

  const isPorts = sidebarSelection?.kind === "ports";
  const isFiles = sidebarSelection?.kind === "files";
  const selectedId = sidebarSelection?.kind === "project" ? sidebarSelection.projectId : null;
  const selected = isPorts || isFiles
    ? undefined
    : (view.projects.find((project) => project.id === selectedId) ?? view.projects[0]);
  const select = (next: SidebarSelection) => {
    setSidebarSelection(next);
    setSelection(noService);
  };
  const navigator = useMemo<Navigator>(
    () => ({
      selectPorts: () => {
        setSidebarSelection({ kind: "ports" });
        setSelection(noService);
      },
      selectProject: (projectId) => {
        setSidebarSelection({ kind: "project", projectId });
        setSelection(noService);
      },
      selectService: (projectId, serviceId) => {
        setSidebarSelection({ kind: "project", projectId });
        setSelection({ kind: "service", serviceId });
      },
    }),
    [],
  );
  useWindowShortcuts({ view, selected, selection, setSelection, navigator });
  useReveal(navigator);
  useEffect(() => onPerfMeasurement(() => setSelection(allServices)), []);

  return (
    <div className="app">
      <div className="contents" inert={isBehindModal}>
        <Sidebar
          view={view}
          selection={
            isPorts || isFiles
              ? sidebarSelection
              : selected
                ? { kind: "project", projectId: selected.id }
                : null
          }
          onSelect={select}
        />
        {isPorts ? (
          <>
            <Toolbar title="Ports" />
            <PortsView view={view} />
          </>
        ) : isFiles ? (
          <>
            <Toolbar title="Files" />
            <FilesView />
          </>
        ) : selected ? (
          <>
            <Toolbar
              title={selected.name}
              actions={<ProjectActions project={selected} view={view} />}
            />
            <ServicesColumn
              project={selected}
              view={view}
              selection={selection}
              onSelect={setSelection}
            />
            {selection.kind === "none" ? (
              <section className="emptyLog" data-column="detail">
                <EmptyState
                  icon={<LinesIcon size={40} />}
                  title="No Service Selected"
                  description="Select a service to see its output."
                  tip={
                    selected.services.length > 0 && (
                      <KeyTip before="or press" keys={`${shortcutLabel(serviceShortcut(0)!)}–9`} />
                    )
                  }
                />
              </section>
            ) : (
              <LogPane project={selected} view={view} selection={selection} />
            )}
          </>
        ) : (
          <>
            <Toolbar title="appd" />
            <section className="emptyColumn" data-column="list">
              <EmptyState
                icon={<FolderIcon size={40} />}
                title="Add Your First Project"
                description={PROJECT_CONCEPT}
                links={[
                  { label: "Import Project…", onClick: () => void importProject() },
                ]}
                tip={
                  <KeyTip
                    before="Press"
                    keys={shortcutLabel(SHORTCUTS.keyboardShortcuts)}
                    after="to see every keyboard shortcut."
                  />
                }
              >
                <button className="button accent" onClick={() => showSheet({ kind: "addProject" })}>
                  Add Project…
                </button>
              </EmptyState>
            </section>
            <section className="emptyLog" data-column="detail">
              <EmptyState
                icon={<LinesIcon size={40} />}
                title="No Service Selected"
                description="Select a service to see its output."
              />
            </section>
          </>
        )}
      </div>
      <Sheets
        view={view}
        onSelectProject={(projectId) => navigator.selectProject(projectId)}
        onSelectService={(projectId, serviceId) => navigator.selectService(projectId, serviceId)}
      />
      {isPaletteOpen && (
        <CommandPalette
          view={view}
          selected={selected}
          selection={selection}
          navigator={navigator}
        />
      )}
      <Alerts view={view} />
      <Announcer view={view} selectedProjectId={selected?.id ?? null} />
    </div>
  );
}

/** Goes where the tray asks: once as the window opens, then on each reveal while it is open. */
function useReveal(navigator: Navigator) {
  useEffect(() => {
    const go = (reveal: Reveal | null) => {
      if (reveal?.kind === "ports") navigator.selectPorts();
      else if (reveal?.serviceId) navigator.selectService(reveal.projectId, reveal.serviceId);
      else if (reveal) navigator.selectProject(reveal.projectId);
    };
    void commands.takeReveal().then(go);
    const unlisten = events.reveal.listen((event) => go(event.payload));
    return () => void unlisten.then((stop) => stop());
  }, [navigator]);
}
