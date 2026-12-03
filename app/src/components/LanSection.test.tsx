// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { mount, tick, type Mounted } from "../test/dom";
import { setTLocale, t } from "../i18n/t";
import { LanSection } from "./LanSection";

const bridge = vi.hoisted(() => vi.fn());
vi.mock("../lib/invoke", () => ({ invoke: bridge }));
let view: Mounted | undefined;
afterEach(() => { view?.unmount(); view = undefined; bridge.mockReset(); });

it("pairs over HTTP from the existing settings without a certificate step", async () => {
  setTLocale("zh-CN");
  const base = "http://192.168.1.10:9882";
  const invite = { url: `${base}/#pair=test-ticket`, qr: "<svg/>", code: "123456", expiresAt: Date.now() + 120000 };
  bridge.mockImplementation((command: string) => Promise.resolve({
    lan_status: { enabled: true, address: "192.168.1.10", port: 9882, url: base,
      addresses: [{ address: "192.168.1.10", name: "LAN" }],
      tls: { certificateSha256: "obsolete-certificate", fingerprint: { hex: "obsolete", base64: "obsolete" } } },
    lan_devices: [], lan_control: { holder: null }, lan_invite: invite,
  }[command]));
  view = mount(<LanSection />);
  await tick();
  const add = [...view.container.querySelectorAll("button")].find(button => button.textContent === t("lanAccess.add"));
  expect(add).toBeDefined();
  await act(async () => { add!.click(); });
  expect(bridge).toHaveBeenCalledWith("lan_invite");
  expect(view.container.textContent).toContain("123456");
  expect(view.container.textContent).toContain(base);
  const certificateButtons = [...view.container.querySelectorAll("button")].filter(button => button.textContent?.includes("证书"));
  console.info(JSON.stringify({ probe: "lan-settings", certificateButtons: certificateButtons.length,
    fingerprintText: view.container.textContent?.includes("obsolete-certificate") }));
  expect(certificateButtons).toHaveLength(0);
  expect(view.container.textContent).not.toContain("obsolete-certificate");
  expect(bridge.mock.calls.some(([command]) => command === "lan_export_ca")).toBe(false);
});
