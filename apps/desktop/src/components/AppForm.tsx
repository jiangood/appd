import { useEffect, useState } from "react";
import { type App, type AppRelations } from "../bindings";
import { editorCommands, type MachineRef } from "../editing";
import {
  appVariables,
  type VariableDraft,
  variableDrafts,
  variableEdits,
} from "../editors";
import { formatList } from "../status";
import { portVariable } from "../targets";
import { closeSheet } from "../ui";
import {
  ChipList,
  ChipToggle,
  CommandField,
  Field,
  FieldGroup,
  FieldHint,
  FieldRow,
  FormSheet,
  SwitchRow,
  TextField,
} from "./Form";
import { TerminalIcon } from "./Icons";
import { appColor } from "./AppsColumn";
import { VariableEditor } from "./VariableEditor";

type Props = {
  /** Every App already configured, for Dependencies and colours. */
  apps: App[];
  /** The App to edit; a new one when absent. */
  editing?: App;
  machine?: MachineRef;
  onAdded?: (app: App) => void;
};

/** Adds or edits an App: Key, working directory, command line, Run before, Port, variables, Dependencies and Start All. */
export function AppForm({ apps, editing, machine, onAdded }: Props) {
  const editor = editorCommands(machine ?? null);
  const [key, setKey] = useState(editing?.key ?? "");
  const [workingDirectory, setWorkingDirectory] = useState(editing?.workingDirectory ?? "");
  const [commandLine, setCommandLine] = useState(editing?.commandLine ?? "");
  const [runBefore, setRunBefore] = useState(editing?.runBefore ?? "");
  const [restartTime, setRestartTime] = useState(editing?.restartTime ?? "");
  const [port, setPort] = useState(editing?.port != null ? String(editing.port) : "");
  const [variables, setVariables] = useState<VariableDraft[]>(() =>
    editing ? variableDrafts(appVariables(editing)) : [],
  );
  const [dependencies, setDependencies] = useState<string[]>(editing?.dependencies ?? []);
  const [isManual, setIsManual] = useState(editing?.isExcludedFromStartAll ?? false);
  const [relations, setRelations] = useState<AppRelations>({ cycles: [], dependents: [] });
  const [error, setError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);

  useEffect(() => {
    if (!editing) return;
    void editor.appRelations(editing.id).then((result) => {
      if (result.status === "ok") setRelations(result.data);
    });
  }, [editing, machine?.id]);

  const index = editing ? apps.findIndex((app) => app.id === editing.id) : apps.length;
  const others = apps.filter((app) => app.id !== editing?.id);
  const trimmedPort = port.trim();

  const portFooter = (() => {
    if (!trimmedPort)
      return "Optional. With a port, the app counts as running once the port accepts connections.";
    const variable = portVariable({ kind: "thisMachine" });
    let footer = `The command gets the port as ${variable}, e.g. “next dev -p ${variable}”. It counts as running once the port accepts connections.`;
    if (variables.some((variable) => variable.name === "PORT"))
      footer += " The PORT variable below is replaced by this port.";
    return footer;
  })();

  const manualFooter = (() => {
    if (!isManual) return "Start All skips it; start it on its own.";
    const dependents = relations.dependents.map((name) => `“${name}”`);
    if (dependents.length === 0) return "Start All skips this app.";
    const verb = dependents.length === 1 ? "depends" : "depend";
    return `Start All skips this app, but still starts it for ${formatList(dependents)}, which ${verb} on it.`;
  })();

  const chooseDirectory = async () => {
    const chosen = await editor.chooseWorkingDirectory(workingDirectory || null);
    if (chosen !== null) setWorkingDirectory(chosen);
  };

  const save = async () => {
    setIsSaving(true);
    setError(null);
    const app = {
      key,
      workingDirectory,
      commandLine,
      port,
      variables: variableEdits(variables),
      dependencies,
      isExcludedFromStartAll: isManual,
      runBefore,
      restartTime,
    };
    if (editing) {
      const result = await editor.editApp(editing.id, app);
      setIsSaving(false);
      if (result.status === "error") return setError(result.error.message);
      closeSheet();
    } else {
      const result = await editor.addApp(app);
      setIsSaving(false);
      if (result.status === "error") return setError(result.error.message);
      closeSheet();
      onAdded?.(result.data);
    }
  };

  return (
    <FormSheet
      icon={<TerminalIcon size={16} />}
      tint={appColor(index)}
      title={editing ? `Edit ${editing.key}` : "New App"}
      hint={`↵ to ${editing ? "save" : "add"}`}
      error={error}
      primaryTitle={editing ? "Save" : "Add App"}
      isPrimaryDisabled={!key.trim() || !workingDirectory.trim() || !commandLine.trim() || isSaving}
      width={580}
      onCancel={closeSheet}
      onSubmit={() => void save()}
    >
      <FieldRow>
        <Field title="Key" note="in logs & CLI">
          {(id) => (
            <TextField id={id} value={key} onChange={setKey} placeholder="web" isMonospaced autoFocus />
          )}
        </Field>
        <Field title="Port" width={120}>
          {(id) => <TextField id={id} value={port} onChange={setPort} placeholder="3000" isMonospaced />}
        </Field>
      </FieldRow>
      <FieldGroup>
        <FieldHint>{portFooter}</FieldHint>
      </FieldGroup>
      <Field title="Command" note="runs in your login shell">
        {(id) => (
          <CommandField
            id={id}
            workingDirectory={workingDirectory}
            commandLine={commandLine}
            onCommandLineChange={setCommandLine}
            onChooseDirectory={() => void chooseDirectory()}
          />
        )}
      </Field>
      <Field
        title="Run before"
        note="optional · same shell, first"
        hint="Runs before the command, in the same shell, e.g. “nvm use”. If it fails, the app doesn’t start."
      >
        {(id) => (
          <TextField id={id} value={runBefore} onChange={setRunBefore} placeholder="nvm use" isMonospaced />
        )}
      </Field>
      <Field
        title="Scheduled restart"
        note="optional · daily"
        hint="Restarts the app at this local time every day while it is running. 24-hour HH:MM, e.g. 03:00."
      >
        {(id) => (
          <TextField id={id} value={restartTime} onChange={setRestartTime} placeholder="03:00" isMonospaced />
        )}
      </Field>
      <Field title="Environment" note="overrides the shared environment · applies on next start">
        {() => <VariableEditor variables={variables} setVariables={setVariables} label="App variables" />}
      </Field>
      {others.length > 0 && (
        <Field
          title="Starts after"
          note="waits until they’re running"
          hint={
            relations.cycles.length > 0
              ? "Apps that already depend on this one can’t be chosen: that would be a cycle."
              : null
          }
        >
          {() => (
            <ChipList label="Starts after">
              {others.map((other) => {
                const cycle = relations.cycles.find((cycle) => cycle.appId === other.id);
                const isOn = dependencies.includes(other.id);
                return (
                  <ChipToggle
                    key={other.id}
                    title={other.key}
                    color={appColor(apps.indexOf(other))}
                    isOn={isOn}
                    isDisabled={cycle !== undefined}
                    help={cycle?.message ?? other.key}
                    onChange={(isOn) =>
                      setDependencies(
                        isOn
                          ? [...dependencies, other.id]
                          : dependencies.filter((id) => id !== other.id),
                      )
                    }
                  />
                );
              })}
            </ChipList>
          )}
        </Field>
      )}
      <SwitchRow title="Manual" detail={manualFooter} isOn={isManual} onChange={setIsManual} />
    </FormSheet>
  );
}
