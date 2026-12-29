import { commands, type Id } from "./bindings";

// The editors' calls, all on this computer. `MachineRef` remains for the
// sheets' shared props; there are no other computers to send them to.

/** A former Machine an editor worked on, by id and by the name it was shown under. */
export type MachineRef = { id: Id; name: string };

/** " on devbox" after an editor's title: nothing on this computer. */
export function onMachine(_machine: MachineRef | null | undefined): string {
  return "";
}

/** The editors' calls. */
export function editorCommands(_machine: MachineRef | null) {
  return {
    suggestedAppKey: commands.suggestedAppKey,
    addApp: commands.addApp,
    editApp: commands.editApp,
    addApps: commands.addApps,
    removeApp: commands.removeApp,
    appRelations: commands.appRelations,
    scanFolder: commands.scanFolder,
    mergeSuggestions: commands.mergeSuggestions,
    chooseFolder: commands.chooseFolder,
    chooseWorkingDirectory: commands.chooseWorkingDirectory,
  };
}

export type EditorCommands = ReturnType<typeof editorCommands>;
