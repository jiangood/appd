import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FilesView } from "./FilesView";

const commands = vi.hoisted(() => ({
  fsPlaces: vi.fn(),
  fsList: vi.fn(),
  fsMkdir: vi.fn(),
  fsRemove: vi.fn(),
  fsExtractZip: vi.fn(),
  chooseUploadFiles: vi.fn(),
  chooseUploadFolder: vi.fn(),
  uploadPaths: vi.fn(),
}));
const ui = vi.hoisted(() => ({ showAlert: vi.fn(), chooseNewFolderName: vi.fn() }));
vi.mock("../bindings", () => ({ commands }));
vi.mock("../ui", () => ui);
vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    onmessage: ((message: unknown) => void) | null = null;
  },
}));

const root = "D:\\ai";
const listing = {
  path: root,
  parent: "D:\\",
  entries: [
    { name: "server", path: `${root}\\server`, isDir: true, size: 0, modifiedMs: null },
    { name: "cvs-server.zip", path: `${root}\\cvs-server.zip`, isDir: false, size: 2048, modifiedMs: null },
    { name: "readme.txt", path: `${root}\\readme.txt`, isDir: false, size: 12, modifiedMs: 0 },
  ],
};

describe("FilesView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    commands.fsPlaces.mockResolvedValue({
      status: "ok",
      data: [{ label: "Home", path: root, kind: "home" }],
    });
    commands.fsList.mockResolvedValue({ status: "ok", data: listing });
    commands.fsMkdir.mockResolvedValue({ status: "ok", data: null });
    commands.fsRemove.mockResolvedValue({ status: "ok", data: null });
    commands.fsExtractZip.mockResolvedValue({
      status: "ok",
      data: { files: 2, directories: 1, bytes: 1024 },
    });
    ui.chooseNewFolderName.mockResolvedValue("deploy");
    commands.chooseUploadFiles.mockResolvedValue(["C:\\local\\app.txt"]);
    commands.uploadPaths.mockResolvedValue({ status: "ok", data: { files: 1, bytes: 512 } });
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  async function renderFiles() {
    render(<FilesView />);
    await screen.findByText("cvs-server.zip");
  }

  it("lists the remote folder, shows a selection and extracts a zip into it", async () => {
    await renderFiles();
    const rows = screen.getAllByRole("option");
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([
      "server, folder",
      "cvs-server.zip, 2.00 KB",
      "readme.txt, 12 B",
    ]);

    fireEvent.click(rows[1]);
    const detail = screen.getByRole("region", { name: "cvs-server.zip" });
    expect(detail.textContent).toContain("Zip archive");
    expect(detail.textContent).toContain("D:\\ai\\cvs-server.zip");

    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Extract Here" })));
    expect(commands.fsExtractZip).toHaveBeenCalledWith("D:\\ai\\cvs-server.zip", expect.anything());
    expect(await screen.findByText("Extracted 2 files (1.00 KB).")).toBeTruthy();
    await waitFor(() => expect(commands.fsList.mock.calls.length).toBeGreaterThanOrEqual(2));
  }, 20_000);

  it("deletes a folder only after confirmation", async () => {
    await renderFiles();
    fireEvent.click(screen.getAllByRole("option")[0]);
    fireEvent.click(screen.getByRole("button", { name: "Delete…" }));

    expect(ui.showAlert).toHaveBeenCalledTimes(1);
    const alert = ui.showAlert.mock.calls[0][0];
    expect(alert).toMatchObject({ kind: "confirm", title: "Delete “server”?", confirmLabel: "Delete" });
    expect(commands.fsRemove).not.toHaveBeenCalled();

    await act(async () => alert.onConfirm());
    expect(commands.fsRemove).toHaveBeenCalledWith("D:\\ai\\server");
    expect(await screen.findByText("Deleted server.")).toBeTruthy();
  }, 20_000);

  it("creates a folder named in the sheet", async () => {
    await renderFiles();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "New Folder…" })));
    expect(ui.chooseNewFolderName).toHaveBeenCalledWith(root);
    expect(commands.fsMkdir).toHaveBeenCalledWith("D:\\ai\\deploy");
    expect(await screen.findByText("Created deploy.")).toBeTruthy();
  }, 20_000);

  it("uploads chosen local files into the current remote folder", async () => {
    await renderFiles();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Upload Files…" })));
    expect(commands.chooseUploadFiles).toHaveBeenCalledOnce();
    expect(commands.uploadPaths).toHaveBeenCalledWith(["C:\\local\\app.txt"], root, expect.anything());
    expect(await screen.findByText("Uploaded 1 file (512 B).")).toBeTruthy();
  }, 20_000);
});
