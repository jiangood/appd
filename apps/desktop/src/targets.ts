// Platform helpers the UI uses for commands and stop dialogs.

const isWindows = typeof navigator !== "undefined" && navigator.platform.startsWith("Win");

/**
 * Whether this is Windows itself, where a process can't be asked to quit
 * (no signals; Ctrl-Break only reaches appd's own console): one appd didn't
 * start is ended at once, and is its own process group.
 */
export function isNativeWindows(): boolean {
  return isWindows;
}

/** How a command line reads the Port: cmd's `%PORT%` on Windows. */
export function portVariable(): string {
  return isWindows ? "%PORT%" : "$PORT";
}
