import { useState } from "react";
import type { Project } from "../bindings";
import { editorCommands, type MachineRef, onMachine } from "../editing";
import { closeSheet } from "../ui";
import { Field, FormSheet, TextField } from "./Form";
import { FolderIcon } from "./Icons";

type Props = {
  /** The Project to edit; a new one when absent. */
  editing?: Project;
  /** The Machine whose Project it is, when it isn't this computer's. */
  machine?: MachineRef;
  onAdded?: (project: Project) => void;
};

/**
 * Adds a Project (its name, which identifies the group of Services, as in
 * Docker Compose) or renames one.
 */
export function ProjectForm({ editing, machine, onAdded }: Props) {
  const editor = editorCommands(machine ?? null);
  const [name, setName] = useState(editing?.name ?? "");
  const [error, setError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);

  const save = async () => {
    setIsSaving(true);
    setError(null);
    if (editing) {
      const result = await editor.editProject(editing.id, name);
      setIsSaving(false);
      if (result.status === "error") return setError(result.error.message);
      closeSheet();
    } else {
      const result = await editor.addProject(name, []);
      setIsSaving(false);
      if (result.status === "error") return setError(result.error.message);
      closeSheet();
      onAdded?.(result.data);
    }
  };

  return (
    <FormSheet
      icon={<FolderIcon size={16} />}
      title={editing ? `Edit ${editing.name}` : `New Project${onMachine(machine)}`}
      subtitle={machine ? `A group of Services on ${machine.name}.` : "A named group of Services."}
      hint={`↩ to ${editing ? "save" : "add"}`}
      error={error}
      primaryTitle={editing ? "Save" : "Add Project"}
      isPrimaryDisabled={!name.trim() || isSaving}
      width={460}
      onCancel={closeSheet}
      onSubmit={() => void save()}
    >
      <Field title="Name" note="lowercase letters, digits and hyphens">
        {(id) => (
          <TextField
            id={id}
            value={name}
            onChange={setName}
            placeholder="my-app"
            isMonospaced
            autoFocus
          />
        )}
      </Field>
    </FormSheet>
  );
}
