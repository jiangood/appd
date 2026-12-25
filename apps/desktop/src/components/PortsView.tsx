import { type CSSProperties, useEffect, useId, useState } from "react";
import { requestStopListener } from "../actions";
import { commands, type ListenerDetails } from "../bindings";
import { type CoreView, findApp } from "../core";
import { SHORTCUTS, shortcutLabel } from "../keyboard";
import { listenerKey, listenerSubtitle, portsText } from "../listeners";
import { spoken } from "../status";
import { isNativeWindows } from "../targets";
import { useUi } from "../ui";
import { EmptyState, KeyTip } from "./EmptyState";
import { ChevronIcon, NetworkIcon } from "./Icons";
import { appColor } from "./AppsColumn";
import styles from "./PortsView.module.css";

/** How often Listeners are rescanned while the Ports view is open. */
const REFRESH_INTERVAL = 2_000;

/**
 * Every Listener on this machine, rescanned every 2 seconds while visible:
 * development servers first, apps and system processes folded below.
 * The selected one's process is shown in full on the right.
 */
export function PortsView({ view }: { view: CoreView }) {
  const [listeners, setListeners] = useState<ListenerDetails[] | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  /** Whether the apps and system processes are unfolded. */
  const [isOthersUnfolded, setOthersUnfolded] = useState(false);
  const { stoppingListeners } = useUi();

  // Restarted when a stop begins or ends, so the list catches up at once.
  useEffect(() => {
    let isCancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = async () => {
      const result = await commands.listeners();
      if (isCancelled) return;
      if (result.status === "ok") setListeners(result.data);
      timer = setTimeout(refresh, REFRESH_INTERVAL);
    };
    void refresh();
    return () => {
      isCancelled = true;
      clearTimeout(timer);
    };
  }, [stoppingListeners]);

  const all = listeners ?? [];
  const development = all.filter((details) => details.listener.kind === "development");
  const others = all.filter((details) => details.listener.kind !== "development");
  const selected = all.find((details) => listenerKey(details) === selectedKey);
  const isShown = (details: ListenerDetails) =>
    isOthersUnfolded || details.listener.kind === "development";
  // Orca follows the selected row, as focus stays on the list.
  const listId = useId();
  const optionId = (key: string) => `${listId}-${key}`;
  const row = (details: ListenerDetails) => {
    const key = listenerKey(details);
    return (
      <ListenerRow
        key={key}
        id={optionId(key)}
        details={details}
        view={view}
        isSelected={key === selectedKey}
        isStopping={stoppingListeners.has(key)}
        onSelect={() => setSelectedKey(key)}
      />
    );
  };

  return (
    <>
      <section className={styles.column} aria-label="Ports" data-column="list">
        {listeners !== null && listeners.length === 0 ? (
          <EmptyState
            icon={<NetworkIcon size={40} />}
            title="No Listeners"
            description="Nothing of yours is listening on a TCP port. Apps you start show up here with their ports, and so does anything else that listens."
            tip={<KeyTip before="Come back with" keys={shortcutLabel(SHORTCUTS.ports)} after="from anywhere." />}
          />
        ) : (
          <ul
            className={styles.list}
            role="listbox"
            aria-label="Listeners"
            aria-activedescendant={selected && isShown(selected) ? optionId(listenerKey(selected)) : undefined}
            tabIndex={0}
          >
            <li className={styles.section} role="presentation">
              Development
            </li>
            {development.map(row)}
            {listeners !== null && development.length === 0 && (
              <li className={`${styles.note} secondary`} role="presentation">
                No development servers are listening.
              </li>
            )}
            {others.length > 0 && (
              <li role="presentation">
                <button
                  className={styles.disclosure}
                  aria-expanded={isOthersUnfolded}
                  onClick={() => setOthersUnfolded(!isOthersUnfolded)}
                >
                  <ChevronIcon className={styles.chevron} size={9} />
                  Apps &amp; System ({others.length})
                </button>
              </li>
            )}
            {isOthersUnfolded && others.map(row)}
          </ul>
        )}
      </section>
      {selected ? (
        <ListenerDetail details={selected} isStopping={stoppingListeners.has(listenerKey(selected))} />
      ) : (
        <section className={styles.detail} aria-label="Listener" data-column="detail">
          <EmptyState
            icon={<NetworkIcon size={40} />}
            title="No Listener Selected"
            description="Select a listener to see its process."
          />
        </section>
      )}
    </>
  );
}

type RowProps = {
  id: string;
  details: ListenerDetails;
  view: CoreView;
  isSelected: boolean;
  isStopping: boolean;
  onSelect: () => void;
};

function ListenerRow({ id, details, view, isSelected, isStopping, onSelect }: RowProps) {
  const { listener, owner } = details;
  const found = listener.owner.kind === "run" ? findApp(view, listener.owner.appId) : null;
  const foundApp = found;
  const color = foundApp ? appColor(foundApp.index) : undefined;
  // An App's Listener is named by its App; others by their process.
  const showsOwner = listener.owner.kind === "unmanaged" && listener.kind !== "development";
  // As one sentence: who, then ports, process, and owner and state.
  const label = [
    foundApp ? spoken(owner) : listener.name,
    portsText(listener),
    listenerSubtitle(listener),
    ...(!foundApp && showsOwner ? [spoken(owner)] : []),
    ...(isStopping ? ["stopping"] : []),
  ];
  return (
    <li
      id={id}
      className={`${styles.row} selectable`}
      role="option"
      aria-selected={isSelected}
      aria-label={label.join(", ")}
      onClick={onSelect}
      style={color ? ({ "--app": color } as CSSProperties) : undefined}
    >
      <span className={styles.ports}>
        {listener.ports.map((port) => (
          <span key={port} className={foundApp ? "portPill" : "mono secondary"}>
            :{port}
          </span>
        ))}
      </span>
      <span className={styles.what}>
        <span className={styles.title}>
          {foundApp ? (
            <span className={styles.appLabel}>{owner}</span>
          ) : (
            <>
              <span className={styles.name}>{listener.name}</span>
              {showsOwner && <span className="secondary">{owner}</span>}
            </>
          )}
        </span>
        <span className={`${styles.subtitle} mono secondary`}>{listenerSubtitle(listener)}</span>
      </span>
      <StopButton details={details} isStopping={isStopping} />
    </li>
  );
}

/** Stop for a Listener: its App for a Run's, otherwise after confirming. Disabled, with why, when refused. */
function StopButton({ details, isStopping }: { details: ListenerDetails; isStopping: boolean }) {
  if (isStopping) return <span className="secondary">Stopping…</span>;
  const isRun = details.listener.owner.kind === "run";
  const reason = details.reasonNotStoppable;
  return (
    <button
      className="button compact"
      disabled={reason !== null}
      title={reason ?? (isRun ? "Stop the app" : "Stop this process")}
      aria-label={`Stop ${isRun ? spoken(details.owner) : details.listener.name}`}
      onClick={(event) => {
        event.stopPropagation();
        requestStopListener(details);
      }}
    >
      {isRun ? "Stop" : "Stop…"}
    </button>
  );
}

function ListenerDetail({ details, isStopping }: { details: ListenerDetails; isStopping: boolean }) {
  const { listener, owner } = details;
  const isWindows = isNativeWindows();
  const fields: [string, string | null, boolean][] = [
    ["Ports", listener.ports.join(", "), true],
    ["Command", listener.command, true],
    ["Executable", listener.executablePath, true],
    ["PID", String(listener.pid), true],
    ["Process Group", isWindows ? null : String(listener.processGroupId), true],
    ["Working Directory", listener.workingDirectory ?? "Unknown", true],
    ["Belongs To", owner, false],
    [isWindows ? "Managed by Windows" : "launchd Job", listener.launchdLabel, true],
  ];
  return (
    <section className={styles.detail} aria-label={`${listener.name} process`} data-column="detail">
      <dl className={styles.form}>
        {fields.map(([label, value, isMono]) =>
          value === null ? null : (
            <div key={label} className={styles.field}>
              <dt>{label}</dt>
              <dd className={isMono ? "mono" : undefined}>{value}</dd>
            </div>
          ),
        )}
      </dl>
      {listener.owner.kind === "unmanaged" && listener.kind === "development" && (
        <p className={styles.footnote}>appd didn’t start this process.</p>
      )}
      <div className={`${styles.form} ${styles.detailActions}`}>
        <StopButton details={details} isStopping={isStopping} />
      </div>
    </section>
  );
}
