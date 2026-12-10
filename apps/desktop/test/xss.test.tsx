// SECURITY.md 9.4 #25: stored data is rendered as text only.
import { render, screen, waitFor, cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const PAYLOADS = [
  "<img src=x onerror=alert(1)>",
  "<script>alert(1)</script>",
  "\"><svg onload=alert(1)>",
  "javascript:alert(1)",
];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd === "login_users") return PAYLOADS.map((name, i) => ({ id: i + 1, name, role: "staff", active: true }));
    throw new Error(`unexpected ${cmd}`);
  }),
}));

import { Lock } from "../src/screens/Lock";
import { t } from "../src/i18n";

afterEach(cleanup);

describe("XSS", () => {
  it("renders hostile user names as plain text", async () => {
    const { container } = render(<Lock onSignedIn={() => {}} onForgot={() => {}} />);
    await waitFor(() => expect(screen.getAllByTestId("user-name")).toHaveLength(PAYLOADS.length));
    expect(container.querySelector("img, script, svg")).toBeNull();
    expect(screen.getAllByTestId("user-name").map((e) => e.textContent)).toEqual(PAYLOADS);
  });

  it("i18n placeholders don't interpret markup", () => {
    expect(t("home.signedInAs", { name: "<b>x</b>", role: "Owner" })).toBe("Signed in as <b>x</b> (Owner)");
  });
});
