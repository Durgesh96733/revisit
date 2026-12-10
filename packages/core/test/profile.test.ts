import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { BUSINESS_TYPES, validateProfile, type Profile } from "../src";

const load = (t: string): Profile =>
  JSON.parse(readFileSync(new URL(`../../../profiles/${t}.json`, import.meta.url), "utf8"));

describe("business profiles", () => {
  it.each(BUSINESS_TYPES)("%s profile is valid", (t) => {
    const p = load(t);
    expect(validateProfile(p)).toEqual([]);
    expect(p.id).toBe(t);
  });

  it("uses business-specific words", () => {
    expect(load("salon").terminology.customer).toBe("Client");
    expect(load("gym").terminology.customer).toBe("Member");
    expect(load("clinic").terminology.customer).toBe("Patient");
  });

  it("clinic defaults to exempt services and no health details in messages", () => {
    const c = load("clinic");
    expect(c.catalogTemplates.every((i) => i.gstRateBp === 0)).toBe(true);
    expect(c.messagingRestrictions?.noHealthDetails).toBe(true);
    expect(c.retention.useFollowUpDate).toBe(true);
  });

  it("rejects floating-point money and bad data", () => {
    const p = structuredClone(load("cafe"));
    p.catalogTemplates[0]!.pricePaise = 90.5;
    p.accentColor = "red";
    p.catalogTemplates[1]!.name = "<img src=x onerror=alert(1)>";
    const errs = validateProfile(p);
    expect(errs.some((e) => e.includes("pricePaise"))).toBe(true);
    expect(errs).toContain("accentColor");
    expect(errs.some((e) => e.includes("catalogTemplates[1].name"))).toBe(true);
  });
});
