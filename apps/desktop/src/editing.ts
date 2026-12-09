import { commands, type Id } from "./bindings";

// The editors' calls, all on this computer. `MachineRef` remains for the
// sheets' shared props; there are no other computers to send them to.

/** A former Machine an editor worked on, by id and by the name it was shown under. */
export type MachineRef = { id: Id; name: string };

/** " on devbox" after an editor's title: nothing on this computer. */
export function onMachine(_machine: MachineRef | null | undefined): string {
  return "";
}

/** The editors' calls, on this computer. */
export function editorCommands(_machine: MachineRef | null) {
  return {
    suggestedProjectKey: commands.suggestedProjectKey,
    suggestedServiceKey: commands.suggestedServiceKey,
    addProject: commands.addProject,
    editProject: commands.editProject,
    scanFolder: commands.scanFolder,
    scanProject: commands.scanProject,
    addService: commands.addService,
    editService: commands.editService,
    addServices: commands.addServices,
    serviceRelations: commands.serviceRelations,
    saveEnvironment: commands.saveEnvironment,
    secretValue: commands.secretValue,
    importProject: commands.importProject,
    chooseFolder: commands.chooseFolder,
    chooseWorkingDirectory: commands.chooseWorkingDirectory,
  };
}

export type EditorCommands = ReturnType<typeof editorCommands>;
