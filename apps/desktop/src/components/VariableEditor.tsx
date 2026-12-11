import type { Dispatch, SetStateAction } from "react";
import { newVariableDraft, type VariableDraft } from "../editors";
import { FormCard } from "./Form";
import { EyeIcon, EyeSlashIcon, LockIcon, LockOpenIcon, MinusCircleIcon, PlusIcon } from "./Icons";
import styles from "./VariableEditor.module.css";

type Props = {
  variables: VariableDraft[];
  setVariables: Dispatch<SetStateAction<VariableDraft[]>>;
  /** Names the table for screen readers, e.g. "Project variables". */
  label: string;
};

/**
 * Edits one layer's variables. Secrets are masked; the eye reveals one, the
 * lock turns a variable into a Secret or back.
 */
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
                type={draft.isSecret && !draft.isRevealed ? "password" : "text"}
                value={draft.value}
                placeholder={draft.isValueKnown ? "value" : "Not set — type a value"}
                aria-label={draft.name ? `Value of ${draft.name}` : "Value"}
                spellCheck={false}
                autoComplete="off"
                onChange={(event) => update(draft.id, { value: event.target.value, isValueKnown: true })}
              />
              {draft.isSecret && (
                <button
                  type="button"
                  className="iconButton"
                  aria-label={draft.isRevealed ? `Hide the value of ${name}` : `Reveal the value of ${name}`}
                  title={draft.isRevealed ? "Hide the value" : "Reveal the value"}
                  onClick={() => update(draft.id, { isRevealed: !draft.isRevealed })}
                >
                  {draft.isRevealed ? <EyeSlashIcon size={13} /> : <EyeIcon size={13} />}
                </button>
              )}
              <button
                type="button"
                className={`iconButton ${draft.isSecret ? styles.secret : ""}`}
                aria-label={draft.isSecret ? `Make ${name} a plain variable` : `Make ${name} a secret`}
                aria-pressed={draft.isSecret}
                title={
                  draft.isSecret
                    ? "Secret: masked here, stored with the other variables in the Project Configuration and Project files. Click to make it a plain variable."
                    : "Make it a secret"
                }
                onClick={() =>
                  update(draft.id, { isSecret: !draft.isSecret, isRevealed: false })
                }
              >
                {draft.isSecret ? <LockIcon size={13} /> : <LockOpenIcon size={13} />}
              </button>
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
