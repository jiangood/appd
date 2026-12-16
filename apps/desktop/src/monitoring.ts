import { useSyncExternalStore } from "react";

/** Whether the main window shows CPU and memory under every Service. */
let monitoring = false;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function isMonitoringOn(): boolean {
  return monitoring;
}

export function setMonitoring(isOn: boolean) {
  if (isOn === monitoring) return;
  monitoring = isOn;
  listeners.forEach((listener) => listener());
}

export function toggleMonitoring() {
  setMonitoring(!monitoring);
}

export function useMonitoring(): boolean {
  return useSyncExternalStore(subscribe, () => monitoring);
}
