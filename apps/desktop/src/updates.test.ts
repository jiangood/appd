import { afterEach, describe, expect, it, vi } from "vitest";
import { checkForUpdate, compareVersions, pickAsset } from "./updates";

const release = {
  tag_name: "v0.12.0",
  html_url: "https://github.com/jiangood/appd/releases/tag/v0.12.0",
  assets: [
    {
      name: "appd_0.12.0_x64-setup.zip",
      browser_download_url: "https://github.com/jiangood/appd/releases/download/v0.12.0/appd_0.12.0_x64-setup.zip",
      digest: `sha256:${"A".repeat(64)}`,
    },
    {
      name: "appd-app_0.12.0_amd64.deb",
      browser_download_url: "https://github.com/jiangood/appd/releases/download/v0.12.0/appd-app_0.12.0_amd64.deb",
    },
  ],
};

function respond(body: unknown, status = 200) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(JSON.stringify(body), { status })),
  );
}

afterEach(() => vi.unstubAllGlobals());

describe("compareVersions", () => {
  it("compares release versions", () => {
    expect(compareVersions("v0.12.0", "0.11.0")).toBeGreaterThan(0);
    expect(compareVersions("0.11.0", "0.11.0")).toBe(0);
    expect(compareVersions("0.9.0", "0.11.0")).toBeLessThan(0);
    expect(compareVersions("1.0", "1.0.0")).toBe(0);
  });

  it("ranks a pre-release below its release", () => {
    expect(compareVersions("1.0.0-rc.1", "1.0.0")).toBeLessThan(0);
    expect(compareVersions("1.0.0", "1.0.0-rc.1")).toBeGreaterThan(0);
    expect(compareVersions("1.0.0-beta.2", "1.0.0-beta.10")).toBeLessThan(0);
  });
});

describe("pickAsset", () => {
  it("picks the Windows installer only on Windows", () => {
    expect(pickAsset(release.assets, "windows")?.name).toBe("appd_0.12.0_x64-setup.zip");
    expect(pickAsset(release.assets, "other")).toBeNull();
  });

  it("still picks an unzipped installer from older releases", () => {
    const legacy = [
      {
        name: "appd_0.12.0_x64-setup.exe",
        browser_download_url: "https://github.com/jiangood/appd/releases/download/v0.12.0/appd_0.12.0_x64-setup.exe",
      },
    ];
    expect(pickAsset(legacy, "windows")?.name).toBe("appd_0.12.0_x64-setup.exe");
  });
});

describe("checkForUpdate", () => {
  it("offers the newest release and its download", async () => {
    respond(release);
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Windows NT 10.0)" });

    const result = await checkForUpdate("0.11.0");

    expect(result).toEqual({
      kind: "available",
      update: {
        version: "0.12.0",
        notesUrl: release.html_url,
        downloadUrl: release.assets[0].browser_download_url,
        direct: { url: release.assets[0].browser_download_url, sha256: "a".repeat(64) },
      },
    });
  });

  it("leaves the digest empty when the release has none", async () => {
    respond({
      ...release,
      assets: [{ ...release.assets[0], digest: undefined }],
    });
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Windows NT 10.0)" });

    const result = await checkForUpdate("0.11.0");

    expect(result).toMatchObject({
      kind: "available",
      update: { direct: { url: release.assets[0].browser_download_url, sha256: null } },
    });
  });

  it("falls back to the release page on Linux", async () => {
    respond(release);
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (X11; Linux x86_64)" });

    const result = await checkForUpdate("0.11.0");

    expect(result).toEqual({
      kind: "available",
      update: { version: "0.12.0", notesUrl: release.html_url, downloadUrl: release.html_url, direct: null },
    });
  });

  it("says when the app is already current", async () => {
    respond(release);
    expect(await checkForUpdate("0.12.0")).toEqual({ kind: "upToDate", version: "0.12.0" });
    expect(await checkForUpdate("0.13.0")).toEqual({ kind: "upToDate", version: "0.13.0" });
  });

  it("explains a failed request", async () => {
    respond({}, 503);
    expect(await checkForUpdate("0.11.0")).toEqual({
      kind: "failed",
      message: "Couldn’t check for updates: GitHub returned 503. Try again later.",
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("offline");
      }),
    );
    expect(await checkForUpdate("0.11.0")).toEqual({
      kind: "failed",
      message: "Couldn’t check for updates. Check your connection and try again.",
    });
  });
});
