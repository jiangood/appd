import { type CSSProperties, type ReactNode, type RefObject, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { commands, type App, type Id, type RunStats } from "../bindings";
import { type CoreView, appStatus } from "../core";
import { isActive } from "../status";
import { appColor } from "./AppsColumn";
import { GaugeIcon } from "./Icons";
import styles from "./Stats.module.css";

export const STATS_INTERVAL = 1_500;
export const HISTORY_LENGTH = 40;

export type StatsHistory = { samples: RunStats[]; peakMemory: number };

export function appendSample(history: StatsHistory | undefined, stats: RunStats | null): StatsHistory | undefined {
  if (!stats) return undefined;
  const previous = history?.samples.at(-1)?.runId === stats.runId ? history : undefined;
  return {
    samples: [...(previous?.samples ?? []), stats].slice(-HISTORY_LENGTH),
    peakMemory: Math.max(previous?.peakMemory ?? 0, stats.memoryBytes),
  };
}

const listeners = new Set<() => void>();
const wanted = new Map<symbol, Id[]>();
let histories = new Map<Id, StatsHistory>();
let timer: ReturnType<typeof setTimeout> | undefined;
let version = 0;
let isSampling = false;
let samplingIds = new Set<Id>();
let needsResample = false;

function wantedIds(): Id[] {
  return [...new Set([...wanted.values()].flat())];
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function notify() {
  version += 1;
  listeners.forEach((listener) => listener());
}

function stopTimer() {
  if (timer === undefined) return;
  clearTimeout(timer);
  timer = undefined;
}

function schedule() {
  stopTimer();
  if (wantedIds().length === 0) return;
  timer = setTimeout(() => {
    timer = undefined;
    void sample();
  }, STATS_INTERVAL);
}

async function sample() {
  const ids = wantedIds();
  if (ids.length === 0) return;
  if (isSampling) {
    if (ids.some((id) => !samplingIds.has(id))) needsResample = true;
    return;
  }
  isSampling = true;
  samplingIds = new Set(ids);
  stopTimer();
  const previous = new Map(ids.map((id) => [id, histories.get(id)?.samples.at(-1) ?? null]));
  const sampled = await Promise.all(
    ids.map(async (id) => {
      try {
        const result = await commands.runStats(id, previous.get(id) ?? null);
        return [id, result.status === "ok" ? result.data : null] as const;
      } catch {
        return [id, null] as const;
      }
    }),
  );
  isSampling = false;
  samplingIds = new Set();
  const live = new Set(wantedIds());
  if (live.size === 0) {
    needsResample = false;
    return;
  }
  const next = new Map(histories);
  for (const [id, stats] of sampled) {
    if (!live.has(id)) continue;
    const updated = appendSample(next.get(id), stats);
    if (updated) next.set(id, updated);
    else next.delete(id);
  }
  histories = next;
  notify();
  if (needsResample) {
    needsResample = false;
    void sample();
  } else {
    schedule();
  }
}

function register(token: symbol, appIds: Id[]) {
  const before = new Set(wantedIds());
  if (appIds.length === 0) wanted.delete(token);
  else wanted.set(token, appIds);
  const afterList = wantedIds();
  const after = new Set(afterList);
  let changed = false;
  for (const id of [...histories.keys()]) {
    if (!after.has(id)) {
      histories.delete(id);
      changed = true;
    }
  }
  if (afterList.length === 0) {
    stopTimer();
    needsResample = false;
    if (changed) notify();
    return;
  }
  const added = afterList.some((id) => !before.has(id));
  if (added) {
    stopTimer();
    void sample();
  } else if (changed) {
    notify();
  }
}

export function useRunStats(appIds: Id[]): Map<Id, StatsHistory> {
  const token = useRef<symbol | null>(null);
  if (token.current === null) token.current = Symbol();
  const key = appIds.join(",");
  useEffect(() => {
    register(token.current!, appIds);
  }, [key]);
  useEffect(() => {
    const current = token.current!;
    return () => register(current, []);
  }, []);
  const snapshot = useSyncExternalStore(subscribe, () => version);
  return useMemo(() => {
    const wantedNow = new Set(appIds);
    const result = new Map<Id, StatsHistory>();
    for (const [id, history] of histories) {
      if (wantedNow.has(id)) result.set(id, history);
    }
    return result;
  }, [snapshot, key]);
}

export function formatCpu(percent: number | null | undefined): string {
  if (percent == null) return "—";
  return `${percent.toFixed(percent < 10 ? 1 : 0)}%`;
}

export function formatMemory(bytes: number): string {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${value} bytes` : `${value.toFixed(value < 10 || unit >= 2 ? 1 : 0)} ${units[unit]}`;
}

export function AppStatsButton({ app, index }: { app: App; index: number }) {
  const [isOpen, setIsOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  return (
    <span className={styles.anchor}>
      <button
        ref={button}
        className="iconButton"
        title={`CPU and memory of ${app.key}`}
        aria-label={`Show CPU and Memory of ${app.key}`}
        aria-expanded={isOpen}
        onClick={(event) => {
          event.stopPropagation();
          setIsOpen(!isOpen);
        }}
      >
        <GaugeIcon size={14} />
      </button>
      {isOpen && (
        <Popover
          label={`CPU and memory of ${app.key}`}
          anchor={button}
          onClose={(returnFocus) => {
            setIsOpen(false);
            if (returnFocus) button.current?.focus();
          }}
        >
          <AppStats app={app} index={index} />
        </Popover>
      )}
    </span>
  );
}

function AppStats({ app, index }: { app: App; index: number }) {
  const history = useRunStats([app.id]).get(app.id);
  const [hasSampled, setHasSampled] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setHasSampled(true), STATS_INTERVAL);
    return () => clearTimeout(timer);
  }, []);
  const latest = history?.samples.at(-1);
  const color = appColor(index);
  return (
    <div className={styles.content} style={{ "--app": color } as CSSProperties}>
      <div className={styles.title}>{app.key}</div>
      {latest && history ? (
        <>
          <StatRow
            title="CPU"
            value={formatCpu(latest.cpuPercent)}
            help="100% is one core fully busy"
            values={history.samples.flatMap((sample) => (sample.cpuPercent == null ? [] : [sample.cpuPercent]))}
            floor={100}
          />
          <StatRow
            title="Memory"
            value={formatMemory(latest.memoryBytes)}
            help="Memory of the Run's processes, counting what they share once"
            values={history.samples.map((sample) => sample.memoryBytes)}
            floor={0}
          />
          <dl className={styles.facts}>
            <dt>Processes</dt>
            <dd>{latest.processCount}</dd>
            <dt title="The most memory used since this was opened">Peak memory</dt>
            <dd>{formatMemory(history.peakMemory)}</dd>
          </dl>
        </>
      ) : (
        <div className="secondary">{hasSampled ? "Not running." : "Measuring…"}</div>
      )}
    </div>
  );
}

function StatRow(props: { title: string; value: string; help: string; values: number[]; floor: number }) {
  const { title, value, help, values, floor } = props;
  return (
    <div className={styles.stat} title={help} role="group" aria-label={`${title} ${value}`}>
      <div className={styles.statLine} aria-hidden="true">
        <span className="secondary">{title}</span>
        <span className={styles.value}>{value}</span>
      </div>
      <Sparkline values={values} top={Math.max(floor, Math.max(0, ...values) * 1.1)} />
    </div>
  );
}

export function Sparkline({ values, top }: { values: number[]; top: number }) {
  const [width, height] = [100, 28];
  const step = width / (HISTORY_LENGTH - 1);
  const points = values.map((value, index) => {
    const x = width - (values.length - 1 - index) * step;
    const y = height * (1 - Math.min(value, top) / (top || 1));
    return `${x.toFixed(2)},${y.toFixed(2)}`;
  });
  const first = points[0]?.split(",")[0];
  return (
    <svg className={styles.sparkline} viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden="true">
      {values.length > 1 && (
        <>
          <polygon className={styles.area} points={`${first},${height} ${points.join(" ")} ${width},${height}`} />
          <polyline className={styles.line} points={points.join(" ")} />
        </>
      )}
    </svg>
  );
}

/** "Stats" in the toolbar: each running App's CPU and memory, and the total. */
export function AppsStats({ view, onClose }: { view: CoreView; onClose: () => void }) {
  const active = view.apps.filter((app) => isActive(appStatus(view, app.id).state));
  const histories = useRunStats(active.map((app) => app.id));
  const measured = view.apps.flatMap((app, index) => {
    const latest = histories.get(app.id)?.samples.at(-1);
    return latest ? [{ app, index, stats: latest }] : [];
  });
  const cpus = measured.map(({ stats }) => stats.cpuPercent);
  const totalCpu = cpus.some((cpu) => cpu == null) ? null : cpus.reduce<number>((sum, cpu) => sum + (cpu ?? 0), 0);
  return (
    <Popover label="Stats of all apps" onClose={() => onClose()}>
      <div className={styles.content}>
        <div className={styles.title}>All apps</div>
        {measured.length === 0 ? (
          <div className="secondary">No apps running.</div>
        ) : (
          <table className={styles.table}>
            <thead>
              <tr className="secondary">
                <th scope="col">App</th>
                <th scope="col">CPU</th>
                <th scope="col">Memory</th>
              </tr>
            </thead>
            <tbody>
              {measured.map(({ app, index, stats }) => (
                <tr key={app.id}>
                  <th scope="row">
                    <span
                      className={styles.swatch}
                      style={{ "--app": appColor(index) } as CSSProperties}
                      aria-hidden="true"
                    />
                    {app.key}
                  </th>
                  <td>{formatCpu(stats.cpuPercent)}</td>
                  <td>{formatMemory(stats.memoryBytes)}</td>
                </tr>
              ))}
            </tbody>
            <tfoot>
              <tr>
                <th scope="row">Total</th>
                <td>{formatCpu(totalCpu)}</td>
                <td>{formatMemory(measured.reduce((sum, { stats }) => sum + stats.memoryBytes, 0))}</td>
              </tr>
            </tfoot>
          </table>
        )}
      </div>
    </Popover>
  );
}

function Popover({
  label,
  anchor,
  onClose,
  children,
}: {
  label: string;
  anchor?: RefObject<HTMLElement | null>;
  onClose: (returnFocus: boolean) => void;
  children: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    panel.current?.focus();
    const closeOutside = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!panel.current?.contains(target) && !anchor?.current?.contains(target)) close.current(false);
    };
    document.addEventListener("mousedown", closeOutside);
    return () => document.removeEventListener("mousedown", closeOutside);
  }, [anchor]);
  return (
    <div
      ref={panel}
      className={styles.popover}
      role="dialog"
      aria-label={label}
      tabIndex={-1}
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          onClose(true);
        }
      }}
    >
      {children}
    </div>
  );
}

// Stats are sampled through `sample` at most once per interval.
void sample;
