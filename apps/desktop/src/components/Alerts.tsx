import {
  dismissUnreadableFiles,
  leaveOrphans,
  start,
  stopHolderAndStart,
  stopListener,
  stopOrphans,
} from "../actions";
import type { BlockedStart } from "../bindings";
import { type CoreView, findApp } from "../core";
import { removeApp } from "../editors";
import { processDescription } from "../listeners";
import { formatList } from "../status";
import { isNativeWindows } from "../targets";
import { type Alert, alertKey, dismissAlert, useUi } from "../ui";
import { Dialog } from "./Dialog";
import { KeyboardShortcutsDialog } from "./KeyboardShortcutsDialog";
import { SettingsDialog } from "./SettingsDialog";

/** The alert on top of the queue, and the progress note while something slow runs. */
export function Alerts({ view }: { view: CoreView }) {
  const { alerts, progress } = useUi();
  const alert = alerts[0];
  return (
    <>
      {alert && <AlertDialog key={alertKey(alert)} alert={alert} view={view} />}
      {progress && (
        <div className="progress" role="status">
          {progress}
        </div>
      )}
    </>
  );
}

function AlertDialog({ alert, view }: { alert: Alert; view: CoreView }) {
  const close = () => dismissAlert(alert);
  const then = (action: () => unknown) => () => {
    close();
    void action();
  };

  switch (alert.kind) {
    case "error":
      return (
        <Dialog
          title="Something went wrong"
          onCancel={close}
          actions={
            <button className="button accent" onClick={close} data-autofocus>
              OK
            </button>
          }
        >
          <p>{alert.message}</p>
        </Dialog>
      );

    case "blockedStart": {
      const { blocked } = alert;
      const name = findApp(view, blocked.appId)?.app.key ?? "The app";
      const holder = blocked.holder;
      const canStopHolder = holder !== null && holder.reasonNotStoppable === null;
      return (
        <Dialog
          title={`${name} can’t start: port ${blocked.port} is in use`}
          onCancel={close}
          actions={
            <>
              <button className="button" onClick={close} data-autofocus>
                Cancel
              </button>
              {blocked.nextFreePort !== null && (
                <button className="button" onClick={then(() => start(blocked.appId, blocked.nextFreePort))}>
                  Start on {blocked.nextFreePort}
                </button>
              )}
              {canStopHolder && (
                <button className="button accent" onClick={then(() => stopHolderAndStart(blocked))}>
                  Stop It and Start
                </button>
              )}
            </>
          }
        >
          {blockedStartMessage(blocked).map((paragraph) => (
            <p key={paragraph}>{paragraph}</p>
          ))}
        </Dialog>
      );
    }

    case "stopListener": {
      const { details } = alert;
      const { listener } = details;
      const ports = listener.ports.join(", ");
      return (
        <Dialog
          title={`Stop ${listener.name} on port${listener.ports.length === 1 ? "" : "s"} ${ports}?`}
          onCancel={close}
          actions={
            <>
              <button className="button" onClick={close} data-autofocus>
                Cancel
              </button>
              <button className="button destructive" onClick={then(() => stopListener(details))}>
                Stop
              </button>
            </>
          }
        >
          <p className="mono">{processDescription(listener)}</p>
          {isNativeWindows(details.target) && (
            <p>Windows can’t ask it to quit: it and the processes it started end at once, without saving anything.</p>
          )}
        </Dialog>
      );
    }

    case "unreadableFiles": {
      const count = alert.files.length;
      return (
        <Dialog
          title={count === 1 ? "1 configuration file couldn’t be loaded" : `${count} configuration files couldn’t be loaded`}
          onCancel={then(() => dismissUnreadableFiles(false))}
          actions={
            <>
              <button className="button" onClick={then(() => dismissUnreadableFiles(true))}>
                Show in File Manager
              </button>
              <button className="button accent" onClick={then(() => dismissUnreadableFiles(false))} data-autofocus>
                OK
              </button>
            </>
          }
        >
          {alert.files.map((file) => (
            <p key={file}>{file}</p>
          ))}
        </Dialog>
      );
    }

    case "orphans": {
      const count = alert.orphans.length;
      return (
        <Dialog
          title={
            count === 1 ? "1 app from the last session is still running" : `${count} apps from the last session are still running`
          }
          onCancel={then(leaveOrphans)}
          actions={
            <>
              <button className="button" onClick={then(leaveOrphans)}>
                Leave Them
              </button>
              <button className="button accent" onClick={then(stopOrphans)} data-autofocus>
                Stop Them
              </button>
            </>
          }
        >
          <p>{alert.orphans.join("\n")}</p>
        </Dialog>
      );
    }

    case "removeApp": {
      const name = findApp(view, alert.appId)?.app.key;
      return (
        <Dialog
          title={`Remove “${name ?? "app"}”?`}
          onCancel={close}
          actions={
            <>
              <button className="button" onClick={close} data-autofocus>
                Cancel
              </button>
              <button className="button destructive" onClick={then(() => removeApp(alert.appId))}>
                Remove
              </button>
            </>
          }
        >
          {removalMessage(alert).map((paragraph) => (
            <p key={paragraph}>{paragraph}</p>
          ))}
        </Dialog>
      );
    }

    case "confirm":
      return (
        <Dialog
          title={alert.title}
          onCancel={close}
          actions={
            <>
              <button className="button" onClick={close} data-autofocus>
                Cancel
              </button>
              <button
                className={`button ${alert.isDestructive ? "destructive" : "accent"}`}
                onClick={then(alert.onConfirm)}
              >
                {alert.confirmLabel}
              </button>
            </>
          }
        >
          <p>{alert.message}</p>
        </Dialog>
      );

    case "settings":
      return <SettingsDialog initialSection={alert.section} onClose={close} />;

    case "keyboardShortcuts":
      return <KeyboardShortcutsDialog onClose={close} />;
  }
}

/** What removing deletes, and which Apps stop depending on a removed one. */
export function removalMessage(alert: Extract<Alert, { kind: "removeApp" }>): string[] {
  const paragraphs = [
    "If it is running it is stopped first. Its configuration is deleted; its folder is not touched.",
  ];
  if (alert.dependents.length > 0) {
    paragraphs.push(`${formatList(alert.dependents.map((name) => `“${name}”`))} will no longer depend on it.`);
  }
  return paragraphs;
}

/** Who holds the port, why it can't be stopped, and what starting elsewhere means. */
export function blockedStartMessage(blocked: BlockedStart): string[] {
  const paragraphs: string[] = [];
  const holder = blocked.holder;
  if (holder) {
    paragraphs.push(`It is held by ${processDescription(holder.listener)}\n(${holder.owner}).`);
    if (holder.reasonNotStoppable) paragraphs.push(holder.reasonNotStoppable);
  } else {
    paragraphs.push("Another process, which appd can’t inspect, is listening on it.");
  }
  if (blocked.nextFreePort === null) {
    paragraphs.push("No free port was found within 100 ports above it.");
  } else if (blocked.dependents.length > 0) {
    const names = formatList(blocked.dependents.map((name) => `“${name}”`));
    const verb = blocked.dependents.length === 1 ? "depends" : "depend";
    paragraphs.push(
      `Starting on ${blocked.nextFreePort}: ${names} ${verb} on it and may still expect port ${blocked.port}.`,
    );
  }
  return paragraphs;
}
