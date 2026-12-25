import {
  type CSSProperties,
  type Dispatch,
  type SetStateAction,
  useState,
} from "react";
import { commands, type App, type AppSuggestion } from "../bindings";
import { editorCommands, type MachineRef, onMachine } from "../editing";
import {
  canSplit,
  directoryLabel,
  draftStartsAfter,
  editedSuggestion,
  mergingDrafts,
  splittingDraft,
  type SuggestionDraft,
  suggestionDrafts,
  suggestionEdits,
} from "../editors";
import { closeSheet } from "../ui";
import {
  ChipList,
  ChipToggle,
  CommandField,
  Field,
  FieldHint,
  FieldRow,
  FolderField,
  FormCard,
  FormSheet,
  TextField,
  Working,
  cardRow,
} from "./Form";
import { ChevronIcon, DetectIcon } from "./Icons";
import { appColor } from "./AppsColumn";
import styles from "./SuggestionReview.module.css";

type Props = {
  drafts: SuggestionDraft[];
  setDrafts: Dispatch<SetStateAction<SuggestionDraft[]>>;
  isScanning: boolean;
  machine?: MachineRef;
  /** The Apps already in the library: new ones can start after them. */
  existingApps?: App[];
  emptyMessage: string;
};

/** The review step after scanning a folder: likely Apps checked, the rest folded away. */
export function SuggestionReview({
  drafts,
  setDrafts,
  isScanning,
  machine,
  existingApps = [],
  emptyMessage,
}: Props) {
  const [expandedId, setExpandedId] = useState<number | null>(null);
  const [isShowingOthers, setIsShowingOthers] = useState(false);
  const [merging, setMerging] = useState<number[] | null>(null);
  const checked = drafts.filter((draft) => draft.isChecked);
  const likely = drafts.filter((draft) => draft.suggestion.isRecommended);
  const others = drafts.filter((draft) => !draft.suggestion.isRecommended);
  const update = (id: number, change: Partial<SuggestionDraft>) =>
    setDrafts((drafts) =>
      drafts.map((draft) =>
        draft.id === id ? { ...draft, ...change } : draft,
      ),
    );

  const color = (draft: SuggestionDraft) => {
    const index = checked.indexOf(draft);
    return index < 0
      ? "var(--state-stopped)"
      : appColor(existingApps.length + index);
  };

  const startsAfterOptions = (draft: SuggestionDraft): StartsAfterOption[] => [
    ...existingApps.map((app, index) => {
      const isOn = draft.startsAfterApps.includes(app.key);
      return {
        id: app.id,
        name: app.key,
        key: app.key,
        color: appColor(index),
        isOn,
        isCycle: false,
        onChange: (isOn: boolean) =>
          update(draft.id, {
            startsAfterApps: isOn
              ? [...draft.startsAfterApps, app.key]
              : draft.startsAfterApps.filter((key) => key !== app.key),
          }),
      };
    }),
    ...checked
      .filter((other) => other.id !== draft.id)
      .map((other) => ({
        id: String(other.id),
        name: other.key,
        key: other.key,
        color: color(other),
        isOn: draft.startsAfter.includes(other.id),
        isCycle: draftStartsAfter(drafts, other, draft),
        onChange: (isOn: boolean) =>
          update(draft.id, {
            startsAfter: isOn
              ? [...draft.startsAfter, other.id]
              : draft.startsAfter.filter((id) => id !== other.id),
          }),
      })),
  ];

  const merge = async () => {
    if (merging === null) return;
    const parts = drafts.filter((draft) => merging.includes(draft.id));
    const merged = await commands.mergeSuggestions(parts.map(editedSuggestion));
    if (merged === null) return;
    const next = mergingDrafts(drafts, merging, merged);
    setDrafts(next);
    setMerging(null);
    setExpandedId(next.find((draft) => !drafts.includes(draft))?.id ?? null);
  };

  const split = (draft: SuggestionDraft) => {
    setDrafts((drafts) => splittingDraft(drafts, draft.id));
    setExpandedId(null);
  };

  const card = (rows: SuggestionDraft[]) => (
    <FormCard>
      {rows.map((draft) => (
        <SuggestionRow
          key={draft.id}
          draft={draft}
          color={color(draft)}
          machine={machine}
          isExpanded={merging === null && expandedId === draft.id}
          onToggleExpanded={() =>
            setExpandedId(expandedId === draft.id ? null : draft.id)
          }
          onChange={(change) => update(draft.id, change)}
          startsAfter={startsAfterOptions(draft)}
          splitTitle={canSplit(draft) ? "Undo merge" : null}
          onSplit={() => split(draft)}
          isPickedToMerge={merging === null ? null : merging.includes(draft.id)}
          onPickToMerge={(isPicked) =>
            setMerging((ids) =>
              ids === null
                ? ids
                : isPicked
                  ? [...ids, draft.id]
                  : ids.filter((id) => id !== draft.id),
            )
          }
        />
      ))}
    </FormCard>
  );

  const note =
    isScanning || drafts.length === 0
      ? null
      : merging !== null
        ? `${merging.length} to merge`
        : checked.length === 0
          ? "none selected"
          : `${checked.length} selected · edit before adding`;
  const showsOthers = isShowingOthers || likely.length === 0 || merging !== null;
  return (
    <Field title="Apps" note={note}>
      {() =>
        isScanning ? (
          <Working>Looking for package.json, Python and Cargo files…</Working>
        ) : drafts.length === 0 ? (
          <FieldHint>{emptyMessage}</FieldHint>
        ) : (
          <div className={styles.groups}>
            {likely.length > 0 && card(likely)}
            {others.length > 0 && (
              <>
                <button
                  type="button"
                  className={`${styles.disclosure} secondary`}
                  aria-expanded={showsOthers}
                  disabled={likely.length === 0 || merging !== null}
                  onClick={() => setIsShowingOthers(!isShowingOthers)}
                >
                  <ChevronIcon size={9} className={showsOthers ? styles.open : undefined} />
                  {others.length} more found
                  <span className={styles.tertiary}> · build steps, other scripts</span>
                </button>
                {showsOthers && card(others)}
              </>
            )}
            {drafts.length > 1 && (
              <div className={styles.mergeBar}>
                {merging === null ? (
                  <>
                    <button type="button" className="button" onClick={() => setMerging([])}>
                      Merge…
                    </button>
                    <span className={`${styles.mergeHint} secondary`}>Run several as one App</span>
                  </>
                ) : (
                  <>
                    <span className={`${styles.mergeHint} secondary`}>Pick the ones to run as one App.</span>
                    <button type="button" className="button" onClick={() => setMerging(null)}>
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="button prominent"
                      disabled={merging.length < 2}
                      onClick={() => void merge()}
                    >
                      Merge into one App
                    </button>
                  </>
                )}
              </div>
            )}
          </div>
        )
      }
    </Field>
  );
}

type StartsAfterOption = {
  id: string;
  name: string;
  key: string;
  color: string;
  isOn: boolean;
  isCycle: boolean;
  onChange: (isOn: boolean) => void;
};

type RowProps = {
  draft: SuggestionDraft;
  color: string;
  machine?: MachineRef;
  isExpanded: boolean;
  onToggleExpanded: () => void;
  onChange: (change: Partial<SuggestionDraft>) => void;
  startsAfter: StartsAfterOption[];
  splitTitle: string | null;
  onSplit: () => void;
  isPickedToMerge: boolean | null;
  onPickToMerge: (isPicked: boolean) => void;
};

function SuggestionRow(props: RowProps) {
  const {
    draft,
    color,
    isExpanded,
    onToggleExpanded,
    onChange,
    startsAfter,
    isPickedToMerge,
  } = props;
  const port = /^\d+$/.test(draft.port.trim()) ? draft.port.trim() : null;
  const chooseDirectory = async () => {
    const workingDirectory = await editorCommands(props.machine ?? null).chooseWorkingDirectory(
      draft.workingDirectory || null,
    );
    if (workingDirectory !== null) onChange({ workingDirectory });
  };
  const after = draft.isChecked ? startsAfter.filter((other) => other.isOn) : [];
  const isMerging = isPickedToMerge !== null;
  return (
    <div
      className={`${styles.row} ${cardRow} ${(isMerging ? isPickedToMerge : draft.isChecked) ? "" : styles.unchecked}`}
      style={{ "--app": color } as CSSProperties}
    >
      <div className={styles.summary} title={`From ${draft.suggestion.foundIn} · ${draft.suggestion.detail}`}>
        <input
          type="checkbox"
          className={styles.checkbox}
          checked={isMerging ? isPickedToMerge : draft.isChecked}
          aria-label={isMerging ? `Merge ${draft.key}` : `Add ${draft.key}`}
          onChange={(event) =>
            isMerging
              ? props.onPickToMerge(event.target.checked)
              : onChange({ isChecked: event.target.checked })
          }
        />
        <span className={styles.swatch} aria-hidden="true" />
        <div
          className={styles.text}
          onClick={isMerging ? () => props.onPickToMerge(!isPickedToMerge) : onToggleExpanded}
        >
          <div className={styles.title}>
            <span className={styles.name}>{draft.key}</span>
            {after.length > 0 && (
              <span className={styles.tertiary}>
                after {after.map((other) => other.key).join(", ")}
              </span>
            )}
          </div>
          <div className={`${styles.directory} mono secondary`}>
            {directoryLabel(draft.workingDirectory)}
          </div>
          <div className={`${styles.commandLine} mono secondary`}>$ {draft.commandLine}</div>
        </div>
        {port && <span className="portPill">:{port}</span>}
        {!isMerging && (
          <button
            type="button"
            className={`iconButton ${styles.expand}`}
            aria-expanded={isExpanded}
            aria-label={isExpanded ? "Close Editor" : `Edit ${draft.key}`}
            onClick={onToggleExpanded}
          >
            <ChevronIcon size={9} className={isExpanded ? styles.up : styles.down} />
          </button>
        )}
      </div>
      {isExpanded && (
        <div className={styles.editor}>
          <FieldRow>
            <Field title="Key">
              {(id) => (
                <TextField
                  id={id}
                  value={draft.key}
                  onChange={(key) => onChange({ key })}
                  placeholder="web"
                  isMonospaced
                  autoFocus
                />
              )}
            </Field>
            <Field title="Port" width={80}>
              {(id) => (
                <TextField
                  id={id}
                  value={draft.port}
                  onChange={(value) => onChange({ port: value })}
                  placeholder="—"
                  isMonospaced
                />
              )}
            </Field>
          </FieldRow>
          <Field title="Command">
            {(id) => (
              <CommandField
                id={id}
                workingDirectory={draft.workingDirectory}
                commandLine={draft.commandLine}
                onCommandLineChange={(commandLine) => onChange({ commandLine })}
                onChooseDirectory={() => void chooseDirectory()}
              />
            )}
          </Field>
          {draft.isChecked && startsAfter.length > 0 && (
            <Field
              title="Starts after"
              note="waits until they’re running"
              hint={
                startsAfter.some((other) => other.isCycle)
                  ? "Apps that already start after this one can’t be chosen: that would be a cycle."
                  : null
              }
            >
              {() => (
                <ChipList label={`${draft.key} starts after`}>
                  {startsAfter.map((other) => (
                    <ChipToggle
                      key={other.id}
                      title={other.name}
                      color={other.color}
                      isOn={other.isOn}
                      isDisabled={other.isCycle && !other.isOn}
                      help={other.isCycle ? `${other.name} already starts after ${draft.key}.` : other.key}
                      onChange={other.onChange}
                    />
                  ))}
                </ChipList>
              )}
            </Field>
          )}
          <div className={styles.footer}>
            <p className={`${styles.foundIn} secondary`}>
              Found in <span className="mono">{draft.suggestion.foundIn}</span> ·{" "}
              <span className="mono">{draft.suggestion.detail}</span>
            </p>
            {props.splitTitle && (
              <button type="button" className="button" onClick={props.onSplit}>
                {props.splitTitle}
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

/** Picks a folder, scans it and adds the Apps the user checks. */
export function DetectAppsForm({
  existingApps = [],
  machine,
  onAdded,
}: {
  existingApps?: App[];
  machine?: MachineRef;
  onAdded?: (appId: string) => void;
}) {
  const editor = editorCommands(machine ?? null);
  const [folder, setFolder] = useState("");
  const [drafts, setDrafts] = useState<SuggestionDraft[]>([]);
  const [isScanning, setIsScanning] = useState(false);
  const [hasScanned, setHasScanned] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);

  const chooseFolder = async () => {
    const chosen = await editor.chooseFolder(folder || null);
    if (chosen === null) return;
    setFolder(chosen);
    setIsScanning(true);
    setError(null);
    const result = await editor.scanFolder(chosen);
    setIsScanning(false);
    setHasScanned(true);
    if (result.status === "error") return setError(result.error.message);
    setDrafts(suggestionDrafts(result.data));
  };

  const count = drafts.filter((draft) => draft.isChecked).length;
  const save = async () => {
    setIsSaving(true);
    const result = await editor.addApps(suggestionEdits(drafts));
    setIsSaving(false);
    if (result.status === "error") return setError(result.error.message);
    closeSheet();
    if (result.data[0]) onAdded?.(result.data[0].id);
  };
  return (
    <FormSheet
      icon={<DetectIcon size={15} />}
      title={`Detect Apps${onMachine(machine)}`}
      hint={count === 0 ? null : "↩ to add"}
      error={error}
      primaryTitle={count === 0 ? "Add Apps" : `Add ${count} App${count === 1 ? "" : "s"}`}
      isPrimaryDisabled={count === 0 || isSaving}
      width={640}
      onCancel={closeSheet}
      onSubmit={() => void save()}
    >
      <Field title="Folder" note="scanned on this computer, read only">
        {() => <FolderField path={folder} onChoose={() => void chooseFolder()} />}
      </Field>
      {hasScanned && (
        <SuggestionReview
          drafts={drafts}
          setDrafts={setDrafts}
          isScanning={isScanning}
          machine={machine}
          existingApps={existingApps}
          emptyMessage="Nothing recognisable was found in that folder."
        />
      )}
    </FormSheet>
  );
}

// Keep AppSuggestion in this module's type graph for tests importing it.
export type { AppSuggestion };
