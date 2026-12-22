/** Helpers for the remote Files view. */

/** Joins a folder and a single entry name using the host's separator. */
export function joinRemotePath(folder: string, name: string): string {
  const separator = folder.includes("\\") ? "\\" : "/";
  return folder.endsWith("/") || folder.endsWith("\\") ? `${folder}${name}` : `${folder}${separator}${name}`;
}

/** A size for the Files view and upload progress: 0 B, 1.5 KB, 4.15 GB. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = -1;
  do {
    value /= 1024;
    unit += 1;
  } while (value >= 1024 && unit < units.length - 1);
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

/** The modified time of a FileEntry, when the server had one. */
export function formatModified(modifiedMs: number | null): string {
  if (modifiedMs === null) return "Unknown";
  const date = new Date(modifiedMs);
  return Number.isNaN(date.getTime()) ? "Unknown" : date.toLocaleString();
}

export function isZipName(name: string): boolean {
  return name.toLowerCase().endsWith(".zip");
}

/** 0–100 for the upload progress bar. */
export function uploadPercent(uploaded: number, total: number): number {
  if (total <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((uploaded / total) * 100)));
}

export function uploadSummaryMessage(files: number, bytes: number): string {
  return `Uploaded ${files} ${files === 1 ? "file" : "files"} (${formatBytes(bytes)}).`;
}

export function extractSummaryMessage(files: number, bytes: number): string {
  return `Extracted ${files} ${files === 1 ? "file" : "files"} (${formatBytes(bytes)}).`;
}
