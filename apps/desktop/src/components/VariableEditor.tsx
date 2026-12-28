import type { Dispatch, SetStateAction } from "react";
import { newVariableDraft, type VariableDraft } from "../editors";
import { FormCard } from "./Form";
import { MinusCircleIcon, PlusIcon } from "./Icons";
import styles from "./VariableEditor.module.css";

type Props = {
  variables: VariableDraft[];
  setVariables: Dispatch<SetStateAction<VariableDraft[]>>;
  /** Names the table for screen readers, e.g. "App environment variables". */
  label: string;
};

/** Edits an App's environment variables. */
export function VariableEditor({ variables, setVariables, label }: Props) {
  const update = (id: number, change: Partial<VariableDraft>) =>
    setVariables((variables) => variables.map((draft) => (draft.id === id ? { ...draft, ...change } : draft)));

  return (
    <FormCard>
      <div role="group" aria-label={label}>
        {variables.map((draft) => {
          const name = draft.name || "variable";
          return (
            <div key={draft.id} className={styles.row}>
              <input
                className={`${styles.name} mono`}
                value={draft.name}
                placeholder="NAME"
                aria-label="Name"
                spellCheck={false}
                autoComplete="off"
                onChange={(event) => update(draft.id, { name: event.target.value })}
              />
              <input
                className={`${styles.value} mono`}
                type="text"
                value={draft.value}
                placeholder="value"
                aria-label={draft.name ? `Value of ${draft.name}` : "Value"}
                spellCheck={false}
                autoComplete="off"
                onChange={(event) => update(draft.id, { value: event.target.value })}
              />
              <button
                type="button"
                className="iconButton"
                aria-label={`Remove ${name}`}
                title="Remove"
                onClick={() => setVariables((variables) => variables.filter((other) => other.id !== draft.id))}
              >
                <MinusCircleIcon size={13} />
              </button>
            </div>
          );
        })}
      </div>
      <button type="button" className={`${styles.add} secondary`} onClick={() => setVariables((variables) => [...variables, newVariableDraft()])}>
        <PlusIcon size={10} />
        Add variable
      </button>
    </FormCard>
  );
}
