import { describe, expect, it } from "vitest";
import { extractSummaryMessage, formatBytes, isZipName, joinRemotePath, uploadPercent, uploadSummaryMessage } from "./files";

describe("remote file helpers", () => {
  it("joins paths with the separator the folder already uses", () => {
    expect(joinRemotePath("D:\\ai\\server", "web")).toBe("D:\\ai\\server\\web");
    expect(joinRemotePath("D:\\", "server")).toBe("D:\\server");
    expect(joinRemotePath("/opt/app", "dist")).toBe("/opt/app/dist");
    expect(joinRemotePath("/", "srv")).toBe("/srv");
  });

  it("formats sizes for files and progress", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1024)).toBe("1.00 KB");
    expect(formatBytes(10.5 * 1024 * 1024)).toBe("10.5 MB");
    expect(formatBytes(4151764394)).toBe("3.87 GB");
    expect(formatBytes(-1)).toBe("—");
  });

  it("recognises zip names without caring about case", () => {
    expect(isZipName("cvs-server.zip")).toBe(true);
    expect(isZipName("BUILD.ZIP")).toBe(true);
    expect(isZipName("readme.txt")).toBe(false);
  });

  it("keeps progress between 0 and 100", () => {
    expect(uploadPercent(0, 0)).toBe(0);
    expect(uploadPercent(0, 100)).toBe(0);
    expect(uploadPercent(50, 100)).toBe(50);
    expect(uploadPercent(200, 100)).toBe(100);
  });

  it("says what was uploaded or extracted", () => {
    expect(uploadSummaryMessage(1, 512)).toBe("Uploaded 1 file (512 B).");
    expect(uploadSummaryMessage(51476, 6053781006)).toBe("Uploaded 51476 files (5.64 GB).");
    expect(extractSummaryMessage(2, 1024)).toBe("Extracted 2 files (1.00 KB).");
  });
});
