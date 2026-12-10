import { useEffect, useMemo, useRef, useState } from "react";
import { formatPaise, formatRateBp, type Profile } from "@revisit/core";
import { api, errorMessage, fieldErrors, type GstMeta, type Item, type MissingHsn, type Role } from "../api";
import { ImportPanel } from "../catalog/ImportPanel";
import { ItemFields } from "../catalog/ItemFields";
import { blankDraft, draftFromInput, draftToInput, type ItemDraft } from "../catalog/itemDraft";
import { t } from "../i18n";

export type CatalogIntent = { kind: "none" } | { kind: "add"; name?: string } | { kind: "search" };

export function Catalog({ profile, role, intent }: { profile: Profile; role: Role; intent: CatalogIntent }) {
  const canEdit = role === "owner" || role === "manager";
  const [items, setItems] = useState<Item[]>([]);
  const [gst, setGst] = useState<GstMeta | null>(null);
  const [gstRegistered, setGstRegistered] = useState(false);
  const [query, setQuery] = useState("");
  const [showInactive, setShowInactive] = useState(false);
  const [editing, setEditing] = useState<{ id: number | null; draft: ItemDraft } | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [importing, setImporting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [missing, setMissing] = useState<MissingHsn[]>([]);
  const searchRef = useRef<HTMLInputElement>(null);

  const load = () => {
    if (canEdit) api.gstItemsMissingHsn().then(setMissing, () => setMissing([]));
    return api.catalogList(showInactive).then(setItems, (e) => setError(errorMessage(e)));
  };

  useEffect(() => {
    api.gstMeta().then(setGst);
    api.businessDetails().then((b) => setGstRegistered(!!b && b.gstStatus !== "unregistered"), () => {});
  }, []);
  useEffect(() => {
    load();
  }, [showInactive]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (intent.kind === "add" && canEdit) {
      const d = blankDraft(profile.catalogTemplates[0]?.type ?? "product", profile.defaultGstRateBp);
      d.name = intent.name ?? "";
      setEditing({ id: null, draft: d });
    } else if (intent.kind === "search") {
      searchRef.current?.focus();
    }
    // `gst` is in the deps so this runs again once the page has rendered.
  }, [intent, canEdit, profile, gst]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? items.filter((i) => i.name.toLowerCase().includes(q) || i.category.toLowerCase().includes(q)) : items;
  }, [items, query]);

  async function save() {
    if (!editing) return;
    const { input, errors: local } = draftToInput(editing.draft);
    setErrors(local);
    if (!input) return;
    try {
      if (editing.id === null) await api.catalogCreate(input);
      else await api.catalogUpdate(editing.id, input);
      setMessage(t("catalog.saved", { name: input.name.trim() }));
      setEditing(null);
      setErrors({});
      load();
    } catch (e) {
      setErrors(fieldErrors(e));
      setError(errorMessage(e));
    }
  }

  if (!gst) return <p>{t("app.loading")}</p>;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="mr-auto text-2xl font-semibold">{t("nav.catalog")}</h1>
        {canEdit && (
          <>
            <button
              className="btn-primary"
              onClick={() => {
                setError(null);
                setEditing({ id: null, draft: blankDraft(profile.catalogTemplates[0]?.type ?? "product", profile.defaultGstRateBp) });
              }}
            >
              {t("catalog.add", { item: profile.terminology.item.toLowerCase() })}
            </button>
            <button className="btn-ghost" onClick={() => setImporting(true)}>{t("setup.items.bulk")}</button>
          </>
        )}
      </div>

      {message && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800" role="status">{message}</p>}
      {error && !editing && <p className="err" role="alert">{error}</p>}
      {canEdit && missing.length > 0 && !editing && (
        <section className="space-y-1 rounded-lg border-l-4 border-amber-400 bg-amber-50 p-3 text-sm text-amber-900">
          <p className="font-medium">{t("catalog.missingHsn", { n: missing.length })}</p>
          <ul className="flex flex-wrap gap-2">
            {missing.slice(0, 12).map((m) => {
              const it = items.find((i) => i.id === m.itemId);
              return (
                <li key={m.itemId}>
                  <button className="underline" disabled={!it} onClick={() => it && setEditing({ id: it.id, draft: draftFromInput(it) })}>{m.name}</button>
                </li>
              );
            })}
            {missing.length > 12 && <li>…</li>}
          </ul>
        </section>
      )}

      {importing && (
        <ImportPanel
          parseText={(text) => api.catalogParseImport(text, profile.defaultGstRateBp)}
          pickFile={() => api.catalogImportCsvFile(profile.defaultGstRateBp)}
          onAccept={async (p) => {
            const n = await api.catalogImport(p.valid);
            setMessage(t("catalog.imported", { count: n }));
            setImporting(false);
            load();
          }}
          onClose={() => setImporting(false)}
        />
      )}

      {editing && (
        <form
          className="card space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <h2 className="text-lg font-semibold">{editing.id === null ? t("catalog.new") : t("catalog.edit")}</h2>
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
            <ItemFields
              draft={editing.draft}
              onChange={(draft) => setEditing({ ...editing, draft })}
              errors={errors}
              profile={profile}
              gst={gst}
              gstRegistered={gstRegistered}
              canMarkFree={role === "owner"}
              services={items.filter((i) => i.type === "service" && i.active).map((i) => ({ id: i.id, name: i.name }))}
            />
          </div>
          {error && <p className="err" role="alert">{error}</p>}
          <div className="flex gap-2">
            <button type="button" className="btn-ghost" onClick={() => { setEditing(null); setErrors({}); setError(null); }}>
              {t("common.cancel")}
            </button>
            <button className="btn-primary">{t("common.save")}</button>
          </div>
        </form>
      )}

      <div className="flex flex-wrap items-center gap-3">
        <input
          ref={searchRef}
          className="input max-w-sm"
          type="search"
          placeholder={t("catalog.search")}
          value={query}
          maxLength={80}
          onChange={(e) => setQuery(e.target.value)}
        />
        {canEdit && (
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={showInactive} onChange={(e) => setShowInactive(e.target.checked)} />
            {t("catalog.showInactive")}
          </label>
        )}
      </div>

      {shown.length === 0 ? (
        <p className="card text-slate-500">{query ? t("catalog.noMatch") : t("catalog.empty")}</p>
      ) : (
        <div className="card overflow-x-auto !p-0">
          <table className="w-full text-left">
            <thead className="text-sm text-slate-500">
              <tr>
                <th className="p-3">{t("item.name")}</th>
                <th className="p-3">{t("item.category")}</th>
                <th className="p-3 text-right">{t("item.price")}</th>
                <th className="p-3 text-right">{t("item.gst")}</th>
                {canEdit && <th className="p-3" />}
              </tr>
            </thead>
            <tbody>
              {shown.map((i) => (
                <tr key={i.id} className={`border-t border-slate-200 dark:border-slate-700 ${i.active ? "" : "opacity-50"}`}>
                  <td className="p-3">
                    <span className="font-medium">{i.name}</span>
                    {i.variants.length > 0 && <span className="block text-sm text-slate-500">{i.variants.join(" · ")}</span>}
                    {!i.active && <span className="text-sm text-slate-500"> ({t("users.inactive")})</span>}
                  </td>
                  <td className="p-3">{i.category}</td>
                  <td className="p-3 text-right tabular-nums">{i.isFree ? t("item.freeShort") : formatPaise(i.pricePaise)}</td>
                  <td className="p-3 text-right">{formatRateBp(i.gstRateBp)}</td>
                  {canEdit && (
                    <td className="space-x-1 p-3 text-right whitespace-nowrap">
                      {i.active && (
                        <button className="btn-ghost !min-h-9 text-sm" onClick={() => { setError(null); setEditing({ id: i.id, draft: draftFromInput(i) }); }}>
                          {t("common.edit")}
                        </button>
                      )}
                      <button
                        className="btn-ghost !min-h-9 text-sm"
                        onClick={() => api.catalogSetActive(i.id, !i.active).then(load, (e) => setError(errorMessage(e)))}
                      >
                        {i.active ? t("users.deactivate") : t("users.activate")}
                      </button>
                    </td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
