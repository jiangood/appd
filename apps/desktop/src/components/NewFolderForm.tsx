import { useState } from "react";
import { Field, FormSheet, TextField } from "./Form";
import { FolderIcon } from "./Icons";

/** Names a new folder on a remote server, inside `parent`. */
export function NewFolderForm({
  parent,
  onDone,
}: {
  parent: string;
  onDone: (name: string | null) => void;
}) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);

  const submit = () => {
    const trimmed = name.trim();
    if (!trimmed) return setError("Enter a folder name.");
    if (/[\\/]/.test(trimmed) || trimmed === "." || trimmed === "..") {
      return setError("A folder name can’t contain / or \\.");
    }
    onDone(trimmed);
  };

  return (
    <FormSheet
      icon={<FolderIcon size={16} />}
      title="New Folder"
      subtitle={
        <>
          In <span className="mono">{parent}</span> on the server.
        </>
      }
      hint="↩ to create"
      error={error}
      primaryTitle="Create"
      isPrimaryDisabled={!name.trim()}
      width={520}
      onCancel={() => onDone(null)}
      onSubmit={submit}
    >
      <Field title="Folder name">
        {(id) => (
          <TextField
            id={id}
            value={name}
            onChange={(value) => {
              setName(value);
              if (error) setError(null);
            }}
            placeholder="deploy"
            autoFocus
          />
        )}
      </Field>
    </FormSheet>
  );
}
