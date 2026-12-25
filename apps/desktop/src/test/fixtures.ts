import type { App, AppRunState, Run, StatusView } from "../bindings";

let next = 0;
const id = () => `00000000-0000-4000-8000-${String(++next).padStart(12, "0")}`;

export function app(key: string, port: number | null = null, changes: Partial<App> = {}): App {
  return {
    id: id(),
    key,
    executionTarget: { kind: "thisMachine" },
    sortOrder: 0,
    workingDirectory: "/tmp",
    commandLine: `run ${key}`,
    environment: {},
    secretNames: [],
    dependencies: [],
    isExcludedFromStartAll: false,
    port,
    ...changes,
  };
}

export function status(appId: string, state: AppRunState, changes: Partial<StatusView> = {}): StatusView {
  return {
    appId,
    state,
    run: null,
    awaitedDependencies: [],
    isRestartNeeded: false,
    failureMessage: null,
    ...changes,
  };
}

export function run(appId: string, changes: Partial<Run> = {}): Run {
  return {
    id: id(),
    appId,
    origin: "mainWindow",
    startedAt: { secs_since_epoch: 1_000, nanos_since_epoch: 0 },
    endedAt: null,
    termination: null,
    failure: null,
    stopOrigin: null,
    wasForceKilled: false,
    port: null,
    portChange: null,
    isPortUnresponsive: false,
    ...changes,
  };
}

export const emptyVariables = { values: {}, secretNames: [] };
export const emptySnapshot = {
  apps: [],
  variables: emptyVariables,
  profiles: [],
  activeProfileID: null,
  statuses: [],
};
