import type {
  App,
  AppRunState,
  CoreEvent,
  Environment,
  EnvironmentProfile,
  Id,
  Snapshot,
  StatusView,
} from "./bindings";

/** What the UI shows: the core's state as of the last event. */
export type CoreView = {
  /** In sidebar order. */
  apps: App[];
  environment: Environment;
  profiles: EnvironmentProfile[];
  activeProfileID: Id | null;
  /** Apps that never ran have no status: they are Stopped. */
  statuses: ReadonlyMap<Id, StatusView>;
};

export function viewFromSnapshot(snapshot: Snapshot): CoreView {
  return {
    apps: sortApps(snapshot.apps),
    environment: snapshot.environment,
    profiles: snapshot.profiles,
    activeProfileID: snapshot.activeProfileID ?? null,
    statuses: new Map(snapshot.statuses.map((status) => [status.appId, status])),
  };
}

/** The view after `event`. Unchanged parts keep their identity. */
export function applyEvent(view: CoreView, event: CoreEvent): CoreView {
  switch (event.kind) {
    case "library": {
      const change = event.event;
      switch (change.kind) {
        case "appAdded":
          return { ...view, apps: sortApps([...view.apps, change.app]) };
        case "appUpdated":
          return {
            ...view,
            apps: sortApps(view.apps.map((app) => (app.id === change.app.id ? change.app : app))),
          };
        case "appRemoved":
          return { ...view, apps: view.apps.filter((app) => app.id !== change.id) };
        case "environmentUpdated":
          return {
            ...view,
            environment: change.environment,
            profiles: change.profiles,
            activeProfileID: change.activeProfileID ?? null,
          };
      }
    }
    case "status": {
      const status = event.event;
      return { ...view, statuses: new Map(view.statuses).set(status.appId, status) };
    }
  }
  return view;
}

export function appState(view: CoreView, appId: Id): AppRunState {
  return view.statuses.get(appId)?.state ?? "stopped";
}

/** The App's status; Stopped with no Run if it never ran. */
export function appStatus(view: CoreView, appId: Id): StatusView {
  return (
    view.statuses.get(appId) ?? {
      appId,
      state: "stopped",
      run: null,
      awaitedDependencies: [],
      isRestartNeeded: false,
      failureMessage: null,
    }
  );
}

/** The App and its position among all Apps (its colour). */
export function findApp(view: CoreView, appId: Id): { app: App; index: number } | null {
  const index = view.apps.findIndex((app) => app.id === appId);
  return index >= 0 ? { app: view.apps[index], index } : null;
}

/** The core's order: by sort order, then key. */
function sortApps(apps: App[]): App[] {
  return apps.toSorted((a, b) => (a.sortOrder ?? 0) - (b.sortOrder ?? 0) || compare(a.key, b.key));
}

function compare(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}
