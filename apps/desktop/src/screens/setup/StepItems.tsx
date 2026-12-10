import { useState } from "react";
import type { Profile } from "@revisit/core";
import { api, errorMessage, isApiError, type GstMeta, type ItemType } from "../../api";
import { ImportPanel } from "../../catalog/ImportPanel";
import { ItemFields } from "../../catalog/ItemFields";
import { blankDraft, draftFromInput, draftToInput, type ItemDraft } from "../../catalog/itemDraft";
import { t } from "../../i18n";

/** Step 1: what do you sell? Templates are pre-ticked; edit, untick or add. */
export function StepItems({
  profile,
  gst,
  gstRegistered,
  drafts,
  setDrafts,
  onNext,
}: {
  profile: Profile;
  gst: GstMeta;
  gstRegistered: boolean;
  drafts: ItemDraft[];
  setDrafts: (d: ItemDraft[]) => void;
  onNext: () => void;
}) {
  const [errors, setErrors] = useState<Record<string, Record<string, string>>>({});
  const [open, setOpen] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const defaultType: ItemType = profile.catalogTemplates[0]?.type ?? "product";
  const selected = drafts.filter((d) => d.selected);
  const update = (d: ItemDraft) => setDrafts(drafts.map((x) => (x.key === d.key ? d : x)));

  async function next() {
    setFormError(null);
    const errs: Record<string, Record<string, string>> = {};
    const inputs = [];
    for (const d of selected) {
      const { input, errors: e } = draftToInput(d);
      if (input) inputs.push(input);
      else errs[d.key] = e;
    }
    if (selected.length === 0) return setFormError(t("setup.items.needOne"));
    setErrors(errs);
    if (Object.keys(errs).length) return setFormError(t("setup.items.fix"));
    setBusy(true);
    try {
      await api.setupSaveItems(inputs);
      onNext();
    } catch (e) {
      if (isApiError(e) && e.items) {
        const byKey: Record<string, Record<string, string>> = {};
        for (const ie of e.items) {
          const d = selected[ie.index];
          if (!d) continue;
          byKey[d.key] = Object.fromEntries(ie.errors.map((f) => [f.field, f.message]));
        }
        setErrors(byKey);
        setOpen(Object.keys(byKey)[0] ?? null);
      }
      setFormError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-2xl font-semibold">{profile.terminology.catalogHeadline}</h1>
        <p className="text-slate-600 dark:text-slate-300">{t("setup.items.intro", { items: profile.terminology.items.toLowerCase() })}</p>
      </div>

      <ul className="space-y-2">
        {drafts.map((d) => {
          const e = errors[d.key] ?? {};
          const isOpen = open === d.key || Object.keys(e).length > 0;
          return (
            <li key={d.key} className={`card !p-3 ${d.selected ? "" : "opacity-60"}`}>
              <div className="grid grid-cols-[auto_1fr_auto] items-start gap-3">
                <input
                  type="checkbox"
                  className="mt-9 h-5 w-5"
                  checked={d.selected}
                  aria-label={t("setup.items.include", { name: d.name || t("item.unnamed") })}
                  onChange={(ev) => update({ ...d, selected: ev.target.checked })}
                />
                <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
                  {isOpen ? (
                    <ItemFields draft={d} onChange={update} errors={e} profile={profile} gst={gst} gstRegistered={gstRegistered} canMarkFree />
                  ) : (
                    <ItemFields draft={d} onChange={update} errors={e} profile={profile} gst={gst} gstRegistered={gstRegistered} canMarkFree compact />
                  )}
                </div>
                <div className="mt-7 flex flex-col gap-1">
                  <button type="button" className="btn-ghost !min-h-9 !px-3 text-sm" onClick={() => setOpen(isOpen ? null : d.key)}>
                    {isOpen ? t("setup.items.less") : t("setup.items.more")}
                  </button>
                  <button
                    type="button"
                    className="btn-ghost !min-h-9 !px-3 text-sm"
                    onClick={() => setDrafts(drafts.filter((x) => x.key !== d.key))}
                  >
                    {t("common.delete")}
                  </button>
                </div>
              </div>
            </li>
          );
        })}
      </ul>

      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn-ghost"
          onClick={() => {
            const d = blankDraft(defaultType, profile.defaultGstRateBp);
            setDrafts([...drafts, d]);
            setOpen(d.key);
          }}
        >
          {t("setup.items.add")}
        </button>
        <button type="button" className="btn-ghost" onClick={() => setImporting(true)}>{t("setup.items.bulk")}</button>
      </div>

      {importing && (
        <ImportPanel
          parseText={(text) => api.setupParseImport(text, drafts.filter((d) => d.selected).map((d) => d.name), profile.defaultGstRateBp)}
          pickFile={() => api.setupImportCsvFile(drafts.filter((d) => d.selected).map((d) => d.name), profile.defaultGstRateBp)}
          onAccept={(p) => {
            setDrafts([...drafts, ...p.valid.map((v) => draftFromInput(v))]);
            setImporting(false);
          }}
          onClose={() => setImporting(false)}
        />
      )}

      {formError && <p className="err" role="alert">{formError}</p>}
      <div className="flex items-center justify-between">
        <span className="text-sm text-slate-500">{t("setup.items.count", { count: selected.length })}</span>
        <button type="button" className="btn-primary" disabled={busy} onClick={next}>
          {busy ? t("common.working") : t("setup.next")}
        </button>
      </div>
    </div>
  );
}
