import { useState } from "react";
import { Field, FormSheet, TextField } from "./Form";
import { FolderIcon } from "./Icons";

/** Types a folder path on a remote server. */
export function RemotePathForm({
  title,
  start,
  onDone,
}: {
  title: string;
  start: string | null;
  onDone: (path: string | null) => void;
}) {
  const [path, setPath] = useState(start ?? "");
  return (
    <FormSheet
      icon={<FolderIcon size={16} />}
      title={title}
      subtitle="The folder on the server."
      hint="↩ to use"
      primaryTitle="Use Folder"
      isPrimaryDisabled={!path.trim()}
      width={520}
      onCancel={() => onDone(null)}
      onSubmit={() => onDone(path.trim())}
    >
      <Field title="Folder path">
        {(id) => (
          <TextField
            id={id}
            value={path}
            onChange={setPath}
            placeholder="C:\projects\my-app"
            isMonospaced
            autoFocus
          />
        )}
      </Field>
    </FormSheet>
  );
}
