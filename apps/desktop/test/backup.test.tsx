import { render, screen, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: unknown }[] = [];
let keyOk = true;
let onlyHere = 0;
let compareOk = true;
let status = { folder: null as string | null, lastOkAt: null as number | null, lastError: null as string | null, overdue: true, retentionYears: 8 };

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "backup_pick_file": return { name: "Revisit-Salon-backup-2026-12-09-2100-00.rvbk", bytes: 123456 };
      case "backup_inspect":
        if (!keyOk) throw { code: "validation", message: "Couldn't open this backup: the Recovery Key is wrong, or the file is damaged." };
        return { createdAt: 0, createdDate: "09/12/2026 21:00", schemaVersion: 7, appVersion: "0.1.0", businessName: "<b>Glow</b>", bills: 120, customers: 45, lastBillDate: "2026-12-09", billsOnlyHere: onlyHere, sameShop: true };
      case "backup_compare":
        return compareOk
          ? { createdDate: "01/12/2026 21:00", sameShop: true, recordsChecked: 420, changed: 0, missing: 0, problems: [], ok: true }
          : { createdDate: "01/12/2026 21:00", sameShop: true, recordsChecked: 420, changed: 1, missing: 0, problems: ["Bill <b>GLOW/26-27/00012</b> was changed."], ok: false };
      case "backup_restore": return {};
      case "backup_status": return status;
      case "backup_choose_folder":
        status = { ...status, folder: "E:\\RevisitBackups" };
        return status;
      case "backup_now":
        status = { ...status, lastOkAt: 1_765_000_000, overdue: false };
        return "Revisit-Salon-backup-2026-12-11-1000-00.rvbk";
      case "update_check": return { enabled: true, current: "0.1.0", available: "0.2.0", notes: null };
      default: throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { CompareFlow, RestoreFlow } from "../src/components/Restore";
import { BackupSection } from "../src/screens/BackupSection";

afterEach(() => { cleanup(); calls.length = 0; keyOk = true; onlyHere = 0; compareOk = true; });

describe("backups", () => {
  it("restores only after showing what the backup holds", async () => {
    const done = vi.fn();
    render(<RestoreFlow replacing onDone={done} onCancel={() => {}} />);
    fireEvent.click(screen.getByText("Choose backup file"));
    const key = await screen.findByLabelText("Recovery Key");
    const open = screen.getByText("Open backup") as HTMLButtonElement;
    expect(open.disabled).toBe(true);
    fireEvent.change(key, { target: { value: "ABCD-EFGH-JKMN-PQRS-TVWX-Y234" } });
    fireEvent.click(open);
    await screen.findByText("120 bills · 45 customers");
    // Text from the backup is shown as text.
    expect(document.body.textContent).toContain("<b>Glow</b>");
    expect(document.querySelector("b")).toBeNull();
    expect(document.body.textContent).toContain("replaces all data");
    expect(calls.some((c) => c.cmd === "backup_restore")).toBe(false);
    fireEvent.click(screen.getByText("Restore this backup"));
    await waitFor(() => expect(done).toHaveBeenCalled());
    expect((calls.find((c) => c.cmd === "backup_restore")!.args as { recoveryKey: string }).recoveryKey).toBe("ABCD-EFGH-JKMN-PQRS-TVWX-Y234");
  });

  it("explains a wrong Recovery Key and restores nothing", async () => {
    keyOk = false;
    render(<RestoreFlow replacing={false} onDone={() => {}} onCancel={() => {}} />);
    fireEvent.click(screen.getByText("Choose backup file"));
    fireEvent.change(await screen.findByLabelText("Recovery Key"), { target: { value: "ABCD-EFGH-JKMN-PQRS-TVWX-Y234" } });
    fireEvent.click(screen.getByText("Open backup"));
    await screen.findByText(/Recovery Key is wrong/);
    expect(calls.some((c) => c.cmd === "backup_restore")).toBe(false);
  });

  it("guides the owner to a folder, then backs up and shows updates", async () => {
    const run = (fn: () => Promise<void>) => { void fn(); };
    render(<BackupSection run={run} note={() => {}} onRestored={() => {}} />);
    await screen.findByText("No backup folder chosen yet.");
    expect((screen.getByText("Back up now") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByText("Choose backup folder"));
    await screen.findByText("Backup folder: E:\\RevisitBackups");
    fireEvent.click(screen.getByText("Back up now"));
    await waitFor(() => expect(calls.some((c) => c.cmd === "backup_now")).toBe(true));
    fireEvent.click(screen.getByText("Check for updates"));
    await screen.findByText("Version 0.2.0 is available (you have 0.1.0).");
    expect(calls.some((c) => c.cmd === "update_install")).toBe(false);
  });

  it("makes the owner confirm before an older backup removes newer bills", async () => {
    onlyHere = 3;
    render(<RestoreFlow replacing onDone={() => {}} onCancel={() => {}} />);
    fireEvent.click(screen.getByText("Choose backup file"));
    fireEvent.change(await screen.findByLabelText("Recovery Key"), { target: { value: "ABCD-EFGH-JKMN-PQRS-TVWX-Y234" } });
    fireEvent.click(screen.getByText("Open backup"));
    await screen.findByText(/3 bills on this computer were made after this backup/);
    const restore = screen.getByText("Restore this backup") as HTMLButtonElement;
    expect(restore.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText("I understand"));
    expect(restore.disabled).toBe(false);
    expect(document.body.textContent).toContain("bill numbers already used");
  });

  it("compares with a backup and lists what changed, as text", async () => {
    compareOk = false;
    render(<CompareFlow onClose={() => {}} />);
    fireEvent.click(screen.getByText("Choose backup file"));
    fireEvent.change(await screen.findByLabelText("Recovery Key"), { target: { value: "ABCD-EFGH-JKMN-PQRS-TVWX-Y234" } });
    fireEvent.click(screen.getByText("Compare"));
    await screen.findByText(/1 changed, 0 missing/);
    expect(document.body.textContent).toContain("Bill <b>GLOW/26-27/00012</b> was changed.");
    expect(document.querySelector("b")).toBeNull();
    expect(calls.some((c) => c.cmd === "backup_restore")).toBe(false);
  });
});
