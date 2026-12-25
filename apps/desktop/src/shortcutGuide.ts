import { appShortcut, isMac, SHORTCUTS, type Shortcut, shortcutLabel } from "./keyboard";

// The Keyboard Shortcuts dialog's content (Ctrl+/): what this window's
// keyboard does, grouped.

export type GuideEntry = {
  title: string;
  keys: string[];
};

export type GuideGroup = { title: string; entries: GuideEntry[] };

const entry = (title: string, ...shortcuts: (Shortcut | string)[]): GuideEntry => ({
  title,
  keys: shortcuts.map((shortcut) => (typeof shortcut === "string" ? shortcut : shortcutLabel(shortcut))),
});

const range = (first: Shortcut) => `${shortcutLabel(first)}…`;

export const CLEAR_LOG = isMac ? "⌃L" : "Ctrl+L";

export const BADGE_MODIFIERS = isMac ? ["⌘", "⌘"] : ["Ctrl", "Ctrl"];

/** Two columns of groups. */
export function shortcutGuide(): GuideGroup[][] {
  return [
    [
      {
        title: "Go",
        entries: [
          entry("Command Palette", SHORTCUTS.palette),
          entry("App 1…9", range(appShortcut(0)!)),
          entry("Previous / Next App", SHORTCUTS.previousApp, SHORTCUTS.nextApp),
          entry("Ports", SHORTCUTS.ports),
        ],
      },
      {
        title: "App",
        entries: [
          entry("Start or Restart", SHORTCUTS.startOrRestart),
          entry("Stop", SHORTCUTS.stop),
          entry("New App", SHORTCUTS.newApp),
        ],
      },
      {
        title: "All Apps",
        entries: [
          entry("Start All", SHORTCUTS.startAll),
          entry("Stop All", SHORTCUTS.stopAll),
        ],
      },
    ],
    [
      {
        title: "Log",
        entries: [
          entry("Filter", { code: "KeyF" }),
          entry("Clear", CLEAR_LOG),
          entry("Scroll a line", "↑", "↓"),
          entry("Scroll a page", "Page Up", "Page Down"),
          entry("Top / Bottom", "Home", "End"),
        ],
      },
      {
        title: "Columns",
        entries: [
          entry("Next / Previous column", "→", "←"),
          entry("Move in a list", "↑", "↓"),
          entry("From the log to the apps", "Esc"),
        ],
      },
      {
        title: "Window",
        entries: [
          entry("Keyboard Shortcuts", SHORTCUTS.keyboardShortcuts),
          entry("Close Window", SHORTCUTS.closeWindow),
          entry("Quit", SHORTCUTS.quit),
        ],
      },
    ],
  ];
}
