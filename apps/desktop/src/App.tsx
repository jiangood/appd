import { useEffect, useMemo, useState } from "react";
import { askAboutFoundOrphans, runLaunchChecks } from "./actions";
import { commands, events, type Reveal } from "./bindings";
import { Alerts } from "./components/Alerts";
import { Announcer } from "./components/Announcer";
import { AppsActions, AppsColumn } from "./components/AppsColumn";
import { CommandPalette } from "./components/CommandPalette";
import { EmptyState, KeyTip } from "./components/EmptyState";
import { FilesView } from "./components/FilesView";
import { FolderIcon, LinesIcon } from "./components/Icons";
import { LogPane } from "./components/LogPane";
import { PortsView } from "./components/PortsView";
import { Sheets } from "./components/Sheets";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { APP_CONCEPT } from "./concepts";
import type { CoreView } from "./core";
import { appShortcut, shortcutLabel } from "./keyboard";
import { loadHome } from "./paths";
import type { Navigator } from "./palette";
import { onPerfMeasurement, runPerfMeasurement } from "./perf";
import { allApps, noApp, type AppSelection, type SidebarSelection } from "./selection";
import { loadSettings, saveSettings, useSettings } from "./settings";
import { useWindowShortcuts } from "./shortcuts";
import { startCore, useCore } from "./store";
import { showSheet, useUi } from "./ui";

let started: Promise<void> | null = null;

function start(): Promise<void> {
  started ??= Promise.all([loadSettings(), loadHome(), startCore()]).then(async () => {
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

/** Sidebar → Apps (or Ports/Files) → log, with the sheets and alerts over them. */
function MainWindow({ view }: { view: CoreView }) {
  const [sidebarSelection, setSidebarSelection] = useState<SidebarSelection>(null);
  const [selection, setSelection] = useState<AppSelection>(noApp);
  const { isPaletteOpen, sheet, alerts } = useUi();
  const isBehindModal = isPaletteOpen || sheet !== null || alerts.length > 0;

  const isPorts = sidebarSelection?.kind === "ports";
  const isFiles = sidebarSelection?.kind === "files";
  const select = (next: SidebarSelection) => {
    setSidebarSelection(next);
    setSelection(noApp);
  };
  const navigator = useMemo<Navigator>(
    () => ({
      selectPorts: () => {
        setSidebarSelection({ kind: "ports" });
        setSelection(noApp);
      },
      selectApp: (appId) => {
        setSidebarSelection(null);
        setSelection({ kind: "app", appId });
      },
    }),
    [],
  );
  useWindowShortcuts({ view, selection, setSelection, navigator });
  useReveal(navigator);
  useEffect(() => onPerfMeasurement(() => setSelection(allApps)), []);

  return (
    <div className="app">
      <div className="contents" inert={isBehindModal}>
        <Sidebar view={view} selection={sidebarSelection} onSelect={select} />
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
        ) : (
          <>
            <Toolbar title="Apps" actions={<AppsActions view={view} />} />
            <AppsColumn view={view} selection={selection} onSelect={setSelection} />
            {selection.kind === "none" ? (
              <section className="emptyLog" data-column="detail">
                <EmptyState
                  icon={<LinesIcon size={40} />}
                  title={view.apps.length === 0 ? "No Apps Yet" : "No App Selected"}
                  description={view.apps.length === 0 ? APP_CONCEPT : "Select an app to see its output."}
                  tip={
                    view.apps.length > 0 && (
                      <KeyTip before="or press" keys={`${shortcutLabel(appShortcut(0)!)}…`} />
                    )
                  }
                >
                  {view.apps.length === 0 && (
                    <>
                      <button className="button accent" onClick={() => showSheet({ kind: "addApp" })}>
                        Add App…
                      </button>
                      <button className="button" onClick={() => showSheet({ kind: "detectApps" })}>
                        Detect from Folder…
                      </button>
                    </>
                  )}
                </EmptyState>
              </section>
            ) : (
              <LogPane view={view} selection={selection} />
            )}
          </>
        )}
      </div>
      <Sheets view={view} onSelectApp={(appId) => navigator.selectApp(appId)} />
      {isPaletteOpen && <CommandPalette view={view} selection={selection} navigator={navigator} />}
      <Alerts view={view} />
      <Announcer view={view} />
    </div>
  );
}

/** Goes where the tray asks: once as the window opens, then on each reveal while it is open. */
function useReveal(navigator: Navigator) {
  useEffect(() => {
    const go = (reveal: Reveal | null) => {
      if (reveal?.kind === "ports") navigator.selectPorts();
      else if (reveal?.kind === "app") navigator.selectApp(reveal.appId);
    };
    void commands.takeReveal().then(go);
    const unlisten = events.reveal.listen((event) => go(event.payload));
    return () => void unlisten.then((stop) => stop());
  }, [navigator]);
}
