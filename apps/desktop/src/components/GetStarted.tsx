import { useEffect } from "react";
import type { Id } from "../bindings";
import type { CoreView } from "../core";
import {
  CHECKLIST_TITLE,
  type ChecklistItem,
  checklistItems,
  hasRunningService,
  hideChecklist,
  isChecklistShown,
  updateOnboarding,
  useIsChecklistReplayed,
  useOnboarding,
} from "../onboarding";
import { showSheet } from "../ui";
import { CheckIcon, ClearIcon } from "./Icons";
import styles from "./GetStarted.module.css";

type Props = {
  view: CoreView;
  /** The Project shown in the window, where Add a service goes first. */
  selectedProjectId: Id | null;
  onSelectProject: (projectId: Id) => void;
};

/**
 * The Get started checklist, at the foot of the sidebar once there is a
 * Project: each row ticks from what is true, an open row takes the user
 * there. It goes away for good when every row is ticked or it is closed;
 * shown again from Help, it stays until closed.
 */
export function GetStarted({ view, selectedProjectId, onSelectProject }: Props) {
  const onboarding = useOnboarding();
  const isReplayed = useIsChecklistReplayed();
  const isShown = onboarding !== null && isChecklistShown(onboarding, view);
  const isRunning = hasRunningService(view);
  const items = onboarding ? checklistItems(view, onboarding) : [];
  const isComplete = items.length > 0 && items.every((item) => item.isDone);

  useEffect(() => {
    if (isShown && isRunning && !onboarding?.hasStartedService) updateOnboarding({ hasStartedService: true });
  }, [isShown, isRunning, onboarding]);
  useEffect(() => {
    if (isShown && isComplete && !isReplayed) updateOnboarding({ isChecklistDone: true });
  }, [isShown, isComplete, isReplayed]);

  if (!isShown || (isComplete && !isReplayed)) return null;
  const doneCount = items.filter((item) => item.isDone).length;
  const act = (item: ChecklistItem) => {
    const selected = view.projects.find((project) => project.id === selectedProjectId);
    if (item.step === "service") {
      const target = selected?.services.length === 0 ? selected : view.projects.find((project) => project.services.length === 0);
      if (target) showSheet({ kind: "detectServices", projectId: target.id });
    } else if (item.step === "start") {
      const target = selected?.services.length ? selected : view.projects.find((project) => project.services.length > 0);
      if (target) onSelectProject(target.id);
    }
  };

  return (
    <section className={styles.checklist} aria-label={CHECKLIST_TITLE}>
      <header className={styles.header}>
        <h2 className={styles.title}>{CHECKLIST_TITLE}</h2>
        <span className={`${styles.count} secondary`}>
          {doneCount} of {items.length}
        </span>
        <button
          className={styles.close}
          aria-label="Hide Get Started"
          title="Hide Get Started"
          onClick={hideChecklist}
        >
          <ClearIcon size={13} />
        </button>
      </header>
      <ul className={styles.items}>
        {items.map((item) => (
          <li key={item.step} className={item.isDone ? styles.done : undefined}>
            <span className={styles.mark} aria-hidden="true">
              {item.isDone && <CheckIcon size={9} />}
            </span>
            {item.isDone ? (
              <span className={styles.label}>
                {item.title}
                <span className="visuallyHidden">, done</span>
              </span>
            ) : (
              <button className={styles.action} onClick={() => act(item)}>
                {item.title}
                {item.isOptional && (
                  <>
                    {" "}
                    <span className={`${styles.optional} secondary`}>(optional)</span>
                  </>
                )}
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

