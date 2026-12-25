import { useEffect } from "react";
import type { Id } from "../bindings";
import { type CoreView, findApp } from "../core";
import { closeSheet, type Sheet, useUi } from "../ui";
import { AddServerForm } from "./AddServerForm";
import { AppForm } from "./AppForm";
import { EnvironmentForm } from "./EnvironmentForm";
import { NewFolderForm } from "./NewFolderForm";
import { RemotePathForm } from "./RemotePathForm";
import { DetectAppsForm } from "./SuggestionReview";

type Props = {
  view: CoreView;
  /** Selects what was just added. */
  onSelectApp: (appId: Id) => void;
};

/** The editor on screen, if any. One whose App went away closes. */
export function Sheets({ view, onSelectApp }: Props) {
  const { sheet } = useUi();
  const content = sheet && sheetContent(sheet, view, onSelectApp);
  const isGone = sheet !== null && !content;
  useEffect(() => {
    if (isGone) closeSheet();
  }, [isGone]);
  return <>{content}</>;
}

function sheetContent(sheet: Sheet, view: CoreView, onSelectApp: Props["onSelectApp"]) {
  switch (sheet.kind) {
    case "addApp":
      return <AppForm apps={view.apps} onAdded={(added) => onSelectApp(added.id)} />;
    case "editApp": {
      const found = findApp(view, sheet.appId);
      return found ? <AppForm key={sheet.appId} apps={view.apps} editing={found.app} /> : null;
    }
    case "detectApps":
      return <DetectAppsForm existingApps={view.apps} onAdded={onSelectApp} />;
    case "environment":
      return <EnvironmentForm view={view} />;
    case "addServer":
      return <AddServerForm />;
    case "remotePath":
      return <RemotePathForm title={sheet.title} start={sheet.start} onDone={sheet.resolve} />;
    case "newFolder":
      return <NewFolderForm parent={sheet.parent} onDone={sheet.resolve} />;
  }
}
