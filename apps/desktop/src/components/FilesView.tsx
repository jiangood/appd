import { Channel } from "@tauri-apps/api/core";
import { type FormEvent, type KeyboardEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import { commands, type DirListing, type ExtractProgress, type FileEntry, type FilePlace, type UploadProgress } from "../bindings";
import {
  extractSummaryMessage,
  formatBytes,
  formatModified,
  isZipName,
  joinRemotePath,
  uploadPercent,
  uploadSummaryMessage,
} from "../files";
import { chooseNewFolderName, showAlert } from "../ui";
import { EmptyState } from "./EmptyState";
import { ArrowUpIcon, ChevronIcon, FileIcon, FolderIcon } from "./Icons";
import { Menu, type MenuItem } from "./Menu";
import styles from "./FilesView.module.css";

/**
 * The active server's folders: browse, upload files or folders, create and
 * delete folders, and extract a zip into the folder that holds it.
 */
export function FilesView() {
  const [places, setPlaces] = useState<FilePlace[]>([]);
  const [listing, setListing] = useState<DirListing | null>(null);
  const [pathInput, setPathInput] = useState("");
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [upload, setUpload] = useState<UploadProgress | null>(null);
  const [extracting, setExtracting] = useState<{ name: string; progress: ExtractProgress } | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const loadSequence = useRef(0);
  const hasListing = useRef(false);
  const listId = useId();
  const optionId = (path: string) => `${listId}-${path}`;

  const loadFolder = useCallback(async (dir: string): Promise<boolean> => {
    const trimmed = dir.trim();
    if (!trimmed) {
      showAlert({ kind: "error", message: "Enter a folder path." });
      return false;
    }
    const sequence = ++loadSequence.current;
    setPathInput(trimmed);
    setIsLoading(true);
    const result = await commands.fsList(trimmed);
    if (sequence !== loadSequence.current) return false;
    setIsLoading(false);
    if (result.status === "error") {
      if (hasListing.current) showAlert({ kind: "error", message: result.error.message });
      else setLoadError(result.error.message);
      return false;
    }
    hasListing.current = true;
    setListing(result.data);
    setPathInput(result.data.path);
    setSelectedPath(null);
    setLoadError(null);
    return true;
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const result = await commands.fsPlaces();
      if (cancelled) return;
      if (result.status === "error") {
        setLoadError(result.error.message);
        setIsLoading(false);
        return;
      }
      setPlaces(result.data);
      const start = result.data.find((place) => place.kind === "home")?.path ?? result.data[0]?.path;
      if (start) await loadFolder(start);
      else {
        setLoadError("No folders are available on the server.");
        setIsLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [loadFolder]);

  const currentPath = listing?.path ?? null;
  const entries = listing?.entries ?? [];
  const selected = entries.find((entry) => entry.path === selectedPath) ?? null;
  const isWorking = isLoading || busy !== null || upload !== null || extracting !== null;

  const refresh = () => {
    if (!currentPath || isWorking) return;
    setNotice(null);
    void loadFolder(currentPath);
  };

  const go = (event: FormEvent) => {
    event.preventDefault();
    if (!isWorking) void loadFolder(pathInput);
  };

  const createFolder = async () => {
    if (!currentPath || isWorking) return;
    const name = await chooseNewFolderName(currentPath);
    if (!name) return;
    setNotice(null);
    setBusy(`Creating ${name}…`);
    const result = await commands.fsMkdir(joinRemotePath(currentPath, name));
    setBusy(null);
    if (result.status === "error") {
      showAlert({ kind: "error", message: result.error.message });
      return;
    }
    setNotice(`Created ${name}.`);
    await loadFolder(currentPath);
  };

  const uploadSelected = async (choose: () => Promise<string[] | null>) => {
    if (!currentPath || upload) return;
    setNotice(null);
    const paths = await choose();
    if (!paths || paths.length === 0) return;
    const target = currentPath;
    setUpload({ label: "", fileIndex: 0, fileCount: 0, uploadedBytes: 0, totalBytes: 0 });
    const progress = new Channel<UploadProgress>();
    progress.onmessage = (update) => setUpload(update);
    const result = await commands.uploadPaths(paths, target, progress);
    setUpload(null);
    if (result.status === "error") {
      showAlert({ kind: "error", message: result.error.message });
      return;
    }
    setNotice(uploadSummaryMessage(result.data.files, result.data.bytes));
    await loadFolder(target);
  };

  const uploadFiles = () => void uploadSelected(() => commands.chooseUploadFiles());
  const uploadFolder = () =>
    void uploadSelected(async () => {
      const folder = await commands.chooseUploadFolder();
      return folder ? [folder] : null;
    });

  const deleteEntry = (entry: FileEntry) => {
    if (!currentPath) return;
    showAlert({
      kind: "confirm",
      title: `Delete “${entry.name}”?`,
      message: `${entry.isDir ? "The folder and everything inside it" : "The file"} will be deleted from the server: ${entry.path}. This can’t be undone.`,
      confirmLabel: "Delete",
      isDestructive: true,
      onConfirm: () => void performDelete(entry),
    });
  };

  const performDelete = async (entry: FileEntry) => {
    const folder = currentPath;
    if (!folder) return;
    setNotice(null);
    setBusy(`Deleting ${entry.name}…`);
    const result = await commands.fsRemove(entry.path);
    setBusy(null);
    if (result.status === "error") {
      showAlert({ kind: "error", message: result.error.message });
      return;
    }
    setNotice(`Deleted ${entry.name}.`);
    await loadFolder(folder);
  };

  const extract = async (entry: FileEntry) => {
    const folder = currentPath;
    if (!folder || extracting) return;
    setNotice(null);
    setExtracting({
      name: entry.name,
      progress: { files: 0, totalFiles: 0, bytes: 0, current: "" },
    });
    const progress = new Channel<ExtractProgress>();
    progress.onmessage = (update) => setExtracting((shown) => (shown ? { ...shown, progress: update } : shown));
    const result = await commands.fsExtractZip(entry.path, progress);
    setExtracting(null);
    if (result.status === "error") {
      showAlert({ kind: "error", message: result.error.message });
      return;
    }
    setNotice(extractSummaryMessage(result.data.files, result.data.bytes));
    await loadFolder(folder);
  };

  const placeItems: MenuItem[] = places.map((place) => ({
    label:
      place.kind === "home"
        ? `Home — ${place.path}`
        : place.kind === "drive"
          ? `${place.label} (${place.path})`
          : `${place.label} — ${place.path}`,
    disabledReason: isWorking ? "Wait for the current action to finish." : null,
    onSelect: () => {
      setNotice(null);
      void loadFolder(place.path);
    },
  }));

  const onListKeyDown = (event: KeyboardEvent) => {
    if (entries.length === 0) return;
    const index = entries.findIndex((entry) => entry.path === selectedPath);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      const next =
        index < 0 ? (step > 0 ? 0 : entries.length - 1) : (index + step + entries.length) % entries.length;
      setSelectedPath(entries[next].path);
    } else if (event.key === "Enter") {
      const chosen = entries[index];
      if (chosen?.isDir && !isWorking) {
        event.preventDefault();
        void loadFolder(chosen.path);
      }
    } else if (event.key === "Backspace" && listing?.parent && !isWorking) {
      event.preventDefault();
      void loadFolder(listing.parent);
    }
  };

  return (
    <>
      <section className={styles.column} aria-label="Files" data-column="list">
        <div className={styles.controls}>
          <div className={styles.pathRow}>
            <button
              className="iconButton"
              aria-label="Up one folder"
              title="Up one folder"
              disabled={!listing?.parent || isWorking}
              onClick={() => listing?.parent && void loadFolder(listing.parent)}
            >
              <ArrowUpIcon size={14} />
            </button>
            <form className={styles.pathForm} onSubmit={go}>
              <input
                className={`${styles.pathInput} mono`}
                value={pathInput}
                aria-label="Folder path"
                spellCheck={false}
                autoComplete="off"
                onChange={(event) => setPathInput(event.target.value)}
                placeholder="C:\projects\my-app"
              />
              <button className="button compact" type="submit" disabled={!pathInput.trim() || isWorking}>
                Go
              </button>
            </form>
          </div>
          <div className={styles.buttonRow}>
            {places.length > 0 && (
              <Menu
                label="Places"
                align="left"
                items={placeItems}
                button={{
                  className: "button compact",
                  content: (
                    <>
                      Places <ChevronIcon size={8} />
                    </>
                  ),
                }}
              />
            )}
            <button className="button compact" disabled={!currentPath || isWorking} onClick={refresh}>
              Refresh
            </button>
            <button className="button compact" disabled={!currentPath || isWorking} onClick={() => void createFolder()}>
              New Folder…
            </button>
            <button className="button compact" disabled={!currentPath || isWorking} onClick={uploadFiles}>
              Upload Files…
            </button>
            <button className="button compact" disabled={!currentPath || isWorking} onClick={uploadFolder}>
              Upload Folder…
            </button>
          </div>
          {upload ? (
            <div className={styles.status} role="status" aria-live="polite">
              <div className={styles.progressHeader}>
                <span className={styles.statusText}>
                  {upload.fileCount > 0
                    ? `Uploading ${upload.label} (${upload.fileIndex + 1} of ${upload.fileCount})`
                    : "Preparing upload…"}
                </span>
                <span className={`mono secondary ${styles.statusMeta}`}>
                  {upload.fileCount > 0 && upload.totalBytes > 0
                    ? `${formatBytes(upload.uploadedBytes)} / ${formatBytes(upload.totalBytes)}`
                    : ""}
                </span>
              </div>
              <div className={styles.progressTrack} aria-hidden="true">
                <span style={{ width: `${uploadPercent(upload.uploadedBytes, upload.totalBytes)}%` }} />
              </div>
            </div>
          ) : extracting ? (
            <div className={styles.status} role="status" aria-live="polite">
              <div className={styles.progressHeader}>
                <span className={styles.statusText}>
                  {extracting.progress.totalFiles > 0
                    ? `Extracting ${extracting.name} (${extracting.progress.files} of ${extracting.progress.totalFiles} files)`
                    : `Preparing ${extracting.name}…`}
                </span>
                <span className={`mono secondary ${styles.statusMeta}`}>
                  {extracting.progress.bytes > 0 ? formatBytes(extracting.progress.bytes) : ""}
                </span>
              </div>
              <div className={styles.progressTrack} aria-hidden="true">
                <span
                  style={{
                    width: `${uploadPercent(extracting.progress.files, extracting.progress.totalFiles)}%`,
                  }}
                />
              </div>
            </div>
          ) : busy ? (
            <p className={styles.status} role="status">
              {busy}
            </p>
          ) : notice ? (
            <p className={styles.status} role="status">
              {notice}
            </p>
          ) : null}
        </div>
        <div className={styles.body}>
          {listing === null ? (
            loadError ? (
              <EmptyState icon={<FolderIcon size={40} />} title="Couldn’t Open Folder" description={loadError}>
                <button className="button" disabled={!pathInput.trim() || isLoading} onClick={() => void loadFolder(pathInput)}>
                  Try Again
                </button>
              </EmptyState>
            ) : (
              <EmptyState icon={<FolderIcon size={40} />} title="Reading Folder…" description="Loading files from the server." />
            )
          ) : entries.length === 0 ? (
            <EmptyState
              icon={<FolderIcon size={40} />}
              title="Empty Folder"
              description="Upload files or a folder here, or create a new folder."
            />
          ) : (
            <ul
              className={styles.list}
              role="listbox"
              aria-label={`Files in ${listing.path}`}
              aria-activedescendant={selected ? optionId(selected.path) : undefined}
              tabIndex={0}
              onKeyDown={onListKeyDown}
            >
              {entries.map((entry) => (
                <li
                  key={entry.path}
                  id={optionId(entry.path)}
                  className={`${styles.row} selectable`}
                  role="option"
                  aria-selected={entry.path === selectedPath}
                  aria-label={`${entry.name}, ${entry.isDir ? "folder" : formatBytes(entry.size)}`}
                  onClick={() => setSelectedPath(entry.path)}
                  onDoubleClick={() => entry.isDir && !isWorking && void loadFolder(entry.path)}
                >
                  {entry.isDir ? (
                    <FolderIcon className={styles.icon} size={14} />
                  ) : (
                    <FileIcon className={styles.icon} size={14} />
                  )}
                  <span className={styles.name}>{entry.name}</span>
                  <span className={`mono secondary ${styles.meta}`}>
                    {entry.isDir ? "Folder" : formatBytes(entry.size)}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
      <section className={styles.detail} aria-label={selected ? selected.name : "File details"} data-column="detail">
        {selected ? (
          <>
            <dl className={styles.form}>
              {(
                [
                  ["Name", selected.name, false],
                  ["Path", selected.path, true],
                  ["Kind", selected.isDir ? "Folder" : isZipName(selected.name) ? "Zip archive" : "File", false],
                  ...(selected.isDir ? [] : ([["Size", formatBytes(selected.size), false]] as [string, string, boolean][])),
                  ["Modified", formatModified(selected.modifiedMs), false],
                ] as [string, string, boolean][]
              ).map(([label, value, isMono]) => (
                <div key={label} className={styles.field}>
                  <dt>{label}</dt>
                  <dd className={isMono ? "mono" : undefined}>{value}</dd>
                </div>
              ))}
            </dl>
            <div className={styles.detailActions}>
              {selected.isDir && (
                <button className="button accent" disabled={isWorking} onClick={() => void loadFolder(selected.path)}>
                  Open Folder
                </button>
              )}
              {!selected.isDir && isZipName(selected.name) && (
                <button className="button accent" disabled={isWorking} onClick={() => void extract(selected)}>
                  Extract Here
                </button>
              )}
              <button className="button destructive" disabled={isWorking} onClick={() => deleteEntry(selected)}>
                Delete…
              </button>
            </div>
            {!selected.isDir && isZipName(selected.name) && (
              <p className={styles.footnote}>
                Extracts into <span className="mono">{listing?.path}</span> on the server. Existing files are replaced;
                stop Services that use them first.
              </p>
            )}
          </>
        ) : (
          <EmptyState
            icon={<FolderIcon size={40} />}
            title="No File Selected"
            description="Select a file or folder to see its details. Upload files or a folder, or choose a .zip to extract it here."
          />
        )}
      </section>
    </>
  );
}
