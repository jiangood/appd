import { commands, type Id } from "./bindings";
import { currentSettings } from "./settings";
import { chooseRemotePath } from "./ui";

// The editors' calls, all on this computer. `MachineRef` remains for the
// sheets' shared props; there are no other computers to send them to.

/** A former Machine an editor worked on, by id and by the name it was shown under. */
export type MachineRef = { id: Id; name: string };

/** " on devbox" after an editor's title: nothing on this computer. */
export function onMachine(_machine: MachineRef | null | undefined): string {
  return "";
}

/** Whether the app is showing another computer's appd. */
export function isRemoteServer(): boolean {
  return currentSettings().activeServer !== null;
}

/** The editors' calls, on this computer or the active server. */
export function editorCommands(_machine: MachineRef | null) {
  const chooseFolder = async (start: string | null): Promise<string | null> =>
    isRemoteServer()
      ? chooseRemotePath("Choose a Folder on the Server", start)
      : commands.chooseFolder(start);
  const chooseWorkingDirectory = async (
    start: string | null,
  ): Promise<string | null> =>
    isRemoteServer()
      ? chooseRemotePath("Choose the Working Directory on the Server", start)
      : commands.chooseWorkingDirectory(start);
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
    importProject: commands.importProject,
    chooseFolder,
    chooseWorkingDirectory,
  };
}

export type EditorCommands = ReturnType<typeof editorCommands>;
