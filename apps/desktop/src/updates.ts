// Check for Updates: asks GitHub Releases for the latest version when the user
// asks, and says where to download it. appd never checks or installs on its own.

const LATEST_RELEASE = "https://api.github.com/repos/jiangood/appd/releases/latest";
const RELEASES = "https://github.com/jiangood/appd/releases";

type ReleaseAsset = {
  name: string;
  browser_download_url: string;
};

type LatestRelease = {
  tag_name?: string;
  html_url?: string;
  assets?: ReleaseAsset[];
};

export type AvailableUpdate = {
  version: string;
  notesUrl: string;
  downloadUrl: string;
};

export type UpdateCheck =
  | { kind: "upToDate"; version: string }
  | { kind: "available"; update: AvailableUpdate }
  | { kind: "failed"; message: string };

/** Asks GitHub Releases for the latest release and compares it with `currentVersion`. */
export async function checkForUpdate(currentVersion: string): Promise<UpdateCheck> {
  let release: LatestRelease;
  try {
    const response = await fetch(LATEST_RELEASE, {
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) {
      return {
        kind: "failed",
        message: `Couldn’t check for updates: GitHub returned ${response.status}. Try again later.`,
      };
    }
    release = (await response.json()) as LatestRelease;
  } catch {
    return {
      kind: "failed",
      message: "Couldn’t check for updates. Check your connection and try again.",
    };
  }

  const version = release.tag_name?.trim().replace(/^v/i, "");
  if (!version || !/^\d/.test(version)) {
    return {
      kind: "failed",
      message: "Couldn’t check for updates: the latest release has no version.",
    };
  }
  if (compareVersions(version, currentVersion) <= 0) {
    return { kind: "upToDate", version: currentVersion };
  }

  const notesUrl = webUrl(release.html_url) ?? `${RELEASES}/tag/v${version}`;
  const asset = pickAsset(release.assets ?? [], platform());
  const downloadUrl = webUrl(asset?.browser_download_url) ?? notesUrl;
  return { kind: "available", update: { version, notesUrl, downloadUrl } };
}

/** Which package to download directly; other systems get the release page. */
export function pickAsset(
  assets: readonly ReleaseAsset[],
  target: "windows" | "other",
): ReleaseAsset | null {
  if (target !== "windows") return null;
  const find = (suffix: string) =>
    assets.find((asset) => asset.name.toLowerCase().endsWith(suffix)) ?? null;
  return find("-setup.zip") ?? find("-setup.exe");
}

export function platform(): "windows" | "other" {
  return /windows/i.test(navigator.userAgent) ? "windows" : "other";
}

/** SemVer comparison: negative, zero or positive as `left` is older, equal or newer. */
export function compareVersions(left: string, right: string): number {
  const a = parseVersion(left);
  const b = parseVersion(right);
  for (let index = 0; index < Math.max(a.core.length, b.core.length, 3); index += 1) {
    const difference = (a.core[index] ?? 0) - (b.core[index] ?? 0);
    if (difference !== 0) return difference;
  }
  if (a.prerelease.length === 0 || b.prerelease.length === 0) {
    return b.prerelease.length - a.prerelease.length;
  }
  for (let index = 0; index < Math.max(a.prerelease.length, b.prerelease.length); index += 1) {
    const x = a.prerelease[index];
    const y = b.prerelease[index];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    const xIsNumber = /^\d+$/.test(x);
    const yIsNumber = /^\d+$/.test(y);
    if (xIsNumber && yIsNumber) {
      const difference = Number(x) - Number(y);
      if (difference !== 0) return difference;
    } else if (xIsNumber) {
      return -1;
    } else if (yIsNumber) {
      return 1;
    } else if (x !== y) {
      return x < y ? -1 : 1;
    }
  }
  return 0;
}

function parseVersion(value: string): { core: number[]; prerelease: string[] } {
  const withoutBuild = value.trim().replace(/^v/i, "").split("+", 1)[0];
  const dash = withoutBuild.indexOf("-");
  const core = dash === -1 ? withoutBuild : withoutBuild.slice(0, dash);
  const prerelease = dash === -1 ? [] : withoutBuild.slice(dash + 1).split(".");
  return {
    core: core.split(".").map((part) => Number.parseInt(part, 10) || 0),
    prerelease,
  };
}

function webUrl(url: string | undefined): string | null {
  return url?.startsWith("https://") ? url : null;
}
