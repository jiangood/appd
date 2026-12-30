import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SettingsDialog } from "./SettingsDialog";

const commands = vi.hoisted(() => ({
  storageFolder: vi.fn(),
  openStorageFolder: vi.fn(),
  appVersion: vi.fn(),
  openUrl: vi.fn(),
  installUpdate: vi.fn(),
}));
vi.mock("../bindings", () => ({ commands }));

afterEach(() => vi.unstubAllGlobals());

describe("SettingsDialog", () => {
  it("shows the current version", async () => {
    commands.appVersion.mockResolvedValue("1.2.3");

    render(<SettingsDialog onClose={() => {}} />);

    expect(await screen.findByText("appd 1.2.3")).toBeTruthy();
  });

  it("shows the folder appd keeps its data in, and opens it", async () => {
    commands.appVersion.mockResolvedValue("1.2.3");
    commands.storageFolder.mockResolvedValue("C:\\Users\\me\\AppData\\Roaming\\appd");
    commands.openStorageFolder.mockResolvedValue({ status: "ok", data: null });

    render(<SettingsDialog initialSection="storage" onClose={() => {}} />);

    expect(screen.getByRole("button", { name: "Storage" }).getAttribute("aria-current")).toBe("true");
    expect(await screen.findByText("C:\\Users\\me\\AppData\\Roaming\\appd")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Open data folder" }));
    await waitFor(() => expect(commands.openStorageFolder).toHaveBeenCalledOnce());
  });

  it("checks for a newer version and opens its download", async () => {
    commands.appVersion.mockResolvedValue("0.11.0");
    commands.openUrl.mockResolvedValue({ status: "ok", data: null });
    commands.installUpdate.mockResolvedValue({ status: "ok", data: null });
    const digest = `sha256:${"a".repeat(64)}`;
    const release = {
      tag_name: "v0.12.0",
      html_url: "https://github.com/jiangood/appd/releases/tag/v0.12.0",
      assets: [
        {
          name: "appd_0.12.0_x64-setup.zip",
          browser_download_url:
            "https://github.com/jiangood/appd/releases/download/v0.12.0/appd_0.12.0_x64-setup.zip",
          digest,
        },
      ],
    };
    const fetchMock = vi.fn(async () => new Response(JSON.stringify(release), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Windows NT 10.0)" });

    render(<SettingsDialog initialSection="updates" onClose={() => {}} />);

    expect(screen.getByRole("button", { name: "Updates" }).getAttribute("aria-current")).toBe("true");
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Check for Updates" }) as HTMLButtonElement).disabled).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "Check for Updates" }));
    expect(await screen.findByText("appd 0.12.0 is available.")).toBeTruthy();
    expect(fetchMock).toHaveBeenCalledWith(
      "https://api.github.com/repos/jiangood/appd/releases/latest",
      expect.objectContaining({ headers: { Accept: "application/vnd.github+json" } }),
    );

    fireEvent.click(screen.getByRole("button", { name: "Release Notes" }));
    await waitFor(() => expect(commands.openUrl).toHaveBeenCalledWith(release.html_url));

    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(commands.openUrl).toHaveBeenCalledWith(release.assets[0].browser_download_url));

    fireEvent.click(screen.getByRole("button", { name: "Upgrade Now" }));
    await waitFor(() =>
      expect(commands.installUpdate).toHaveBeenCalledWith(release.assets[0].browser_download_url, "a".repeat(64)),
    );
    expect(await screen.findByText("Downloading and installing appd 0.12.0… appd will close and reopen.")).toBeTruthy();
  });

  it("says when appd is up to date or why it couldn't check", async () => {
    commands.appVersion.mockResolvedValue("0.11.0");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ tag_name: "v0.11.0", html_url: "" }), { status: 200 })),
    );

    render(<SettingsDialog initialSection="updates" onClose={() => {}} />);

    const check = await screen.findByRole("button", { name: "Check for Updates" });
    fireEvent.click(check);
    expect(await screen.findByText("You’re running the latest version of appd.")).toBeTruthy();

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("offline");
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Check Again" }));
    expect(
      await screen.findByText("Couldn’t check for updates. Check your connection and try again."),
    ).toBeTruthy();
  });
});
