import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SettingsDialog } from "./SettingsDialog";

const commands = vi.hoisted(() => ({
  storageFolder: vi.fn(),
  openStorageFolder: vi.fn(),
}));
vi.mock("../bindings", () => ({ commands }));

describe("SettingsDialog", () => {
  it("shows the folder appd keeps its data in, and opens it", async () => {
    commands.storageFolder.mockResolvedValue("C:\\Users\\me\\AppData\\Roaming\\appd");
    commands.openStorageFolder.mockResolvedValue({ status: "ok", data: null });

    render(<SettingsDialog initialSection="storage" onClose={() => {}} />);

    expect(screen.getByRole("button", { name: "Storage" }).getAttribute("aria-current")).toBe("true");
    expect(await screen.findByText("C:\\Users\\me\\AppData\\Roaming\\appd")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Open data folder" }));
    await waitFor(() => expect(commands.openStorageFolder).toHaveBeenCalledOnce());
  });
});
