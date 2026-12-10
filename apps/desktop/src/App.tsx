import { useCallback, useEffect, useRef, useState } from "react";
import type { Profile } from "@revisit/core";
import { api, errorMessage, type AppStatus, type LoginResult } from "./api";
import { t } from "./i18n";
import { Lock, Recover } from "./screens/Lock";
import { CommandPalette, type Command } from "./components/CommandPalette";
import { Catalog, type CatalogIntent } from "./screens/Catalog";
import { Wizard } from "./screens/setup/Wizard";
import { Settings } from "./screens/Settings";
import { Billing } from "./screens/Billing";
import { Bills } from "./screens/Bills";
import { DayEnd } from "./screens/DayEnd";
import { Messages } from "./screens/Messages";
import { Customers } from "./screens/Customers";
import { Retention } from "./screens/Retention";
import { CheckIn } from "./screens/CheckIn";
import { MyDay, Reports } from "./screens/Reports";
import { Appointments } from "./screens/Appointments";
import { Stock } from "./screens/Stock";
import { Gst } from "./screens/Gst";

type Page = "billing" | "checkin" | "bills" | "messages" | "customers" | "retention" | "day" | "catalog" | "settings" | "reports" | "appointments" | "stock" | "gst";
const HEARTBEAT_MS = 30_000;
const POLL_MS = 10_000;

export function App() {
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [fatal, setFatal] = useState<string | null>(null);
  const [profile, setProfile] = useState<Profile | null>(null);
  const [recovering, setRecovering] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  // Bumped on every sign-in/out so all screen state is thrown away on user switch.
  const [sessionKey, setSessionKey] = useState(0);
  const [page, setPage] = useState<Page>("billing");
  const [intent, setIntent] = useState<CatalogIntent>({ kind: "none" });
  const [palette, setPalette] = useState(false);
  const [lastUserId, setLastUserId] = useState<number | null>(null);
  const [openCustomer, setOpenCustomer] = useState<number | null>(null);
  const [gstOn, setGstOn] = useState(false);
  const signedIn_ = status?.session != null;
  // GST menu: shown while the business is GST-registered (rechecked when
  // the page changes, e.g. after a change in Settings → Tax).
  useEffect(() => {
    if (!signedIn_) return;
    api.businessDetails().then((b) => setGstOn(!!b && b.gstStatus !== "unregistered"), () => setGstOn(false));
  }, [signedIn_, page]);
  const lastBeat = useRef(0);

  const refresh = useCallback(async () => {
    try {
      const s = await api.status();
      if (s.state === "fatal") return setFatal(s.message);
      setStatus((prev) => {
        if (prev?.session && !s.session) {
          setSessionKey((k) => k + 1); // auto-locked by backend
          setPage("billing");
          setPalette(false);
          setNotice(t("app.autoLocked", { min: Math.round(s.idle_timeout_secs / 60) }));
        }
        return s;
      });
    } catch (e) {
      setFatal(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    api.profile().then((p) => {
      setProfile(p);
      document.documentElement.style.setProperty("--accent", p.accentColor);
      document.title = p.productName;
    }, () => {});
    refresh();
    const poll = setInterval(refresh, POLL_MS);
    const onActivity = () => {
      const now = Date.now();
      if (now - lastBeat.current > HEARTBEAT_MS) {
        lastBeat.current = now;
        api.heartbeat().catch(() => {});
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((p) => !p);
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keydown", onActivity);
    window.addEventListener("pointerdown", onActivity);
    return () => {
      clearInterval(poll);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keydown", onActivity);
      window.removeEventListener("pointerdown", onActivity);
    };
  }, [refresh]);

  const signedIn = (r: LoginResult) => {
    setLastUserId(r.session.user_id);
    setSessionKey((k) => k + 1);
    setPage("billing");
    setPalette(false);
    setNotice(r.lockouts_since_last_owner_login > 0 ? t("app.lockouts", { count: r.lockouts_since_last_owner_login }) : null);
    refresh();
  };

  const lock = async () => {
    await api.logout().catch(() => {});
    setPalette(false);
    setSessionKey((k) => k + 1);
    setNotice(null);
    refresh();
  };

  if (fatal) {
    return (
      <div className="card mx-auto mt-16 max-w-xl">
        <h1 className="mb-2 text-xl font-semibold">{t("app.fatalTitle")}</h1>
        <p>{fatal}</p>
      </div>
    );
  }
  if (!status || !profile) return <p className="p-8">{t("app.loading")}</p>;

  if (!status.setup_complete) return <Wizard profile={profile} onDone={refresh} />;

  if (!status.session) {
    return recovering ? (
      <Recover onDone={(msg) => { setRecovering(false); setNotice(msg || null); }} />
    ) : (
      <>
        {notice && <p className="mx-auto mt-4 max-w-2xl rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{notice}</p>}
        <Lock key={sessionKey} lastUserId={lastUserId} onSignedIn={signedIn} onForgot={() => setRecovering(true)} />
      </>
    );
  }

  const s = status.session;
  const isOwner = s.role === "owner";
  const canEditCatalog = isOwner || s.role === "manager";
  const hasCheckin = profile.modules.includes("checkIn");
  const hasAppointments = profile.modules.includes("appointments");
  const hasStock = profile.modules.includes("stock");
  const hasMemberships = profile.modules.includes("memberships");
  const openCatalog = (i: CatalogIntent) => {
    setIntent(i);
    setPage("catalog");
  };
  const itemWord = profile.terminology.item.toLowerCase();
  const commands: Command[] = [
    ...(canEditCatalog ? [{ id: "add", label: t("palette.addItem", { item: itemWord }), hint: t("nav.catalog"), run: () => openCatalog({ kind: "add" }) }] : []),
    { id: "find", label: canEditCatalog ? t("palette.editPrice") : t("palette.findItem"), hint: t("nav.catalog"), run: () => openCatalog({ kind: "search" }) },
    { id: "catalog", label: t("palette.openCatalog"), run: () => openCatalog({ kind: "none" }) },
    { id: "billing", label: t("nav.billing"), hint: "F9", run: () => setPage("billing") },
    ...(hasCheckin ? [{ id: "checkin", label: t("nav.checkin"), run: () => setPage("checkin") }] : []),
    { id: "bills", label: t("nav.bills"), run: () => setPage("bills") },
    ...(hasAppointments ? [{ id: "appointments", label: t("nav.appointments"), run: () => setPage("appointments") }] : []),
    ...(hasStock ? [{ id: "stock", label: t("nav.stock"), run: () => setPage("stock") }] : []),
    ...(canEditCatalog ? [{ id: "reports", label: t("nav.reports"), run: () => setPage("reports") }] : []),
    ...(canEditCatalog && gstOn ? [{ id: "gst", label: t("nav.gst"), run: () => setPage("gst") }] : []),
    { id: "messages", label: t("nav.messages"), run: () => setPage("messages") },
    { id: "customers", label: t("nav.customers", { customers: profile.terminology.customers }), run: () => { setOpenCustomer(null); setPage("customers"); } },
    ...(canEditCatalog ? [{ id: "retention", label: t("nav.retention"), run: () => setPage("retention") }] : []),
    ...(canEditCatalog ? [{ id: "day", label: t("nav.dayEnd"), run: () => setPage("day") }] : []),
    ...(isOwner ? [{ id: "settings", label: t("nav.settings"), run: () => setPage("settings") }] : []),
    { id: "lock", label: t("nav.lock"), hint: t("palette.lockHint"), run: lock },
  ];
  return (
    <div className="flex h-full" key={sessionKey}>
      <nav className="flex w-56 flex-col gap-1 bg-white p-4 shadow-sm dark:bg-slate-800">
        <div className="mb-4 font-semibold text-accent">{profile.productName}</div>
        <button className="btn-ghost justify-start" onClick={() => setPage("billing")}>{t("nav.billing")}</button>
        {hasCheckin && <button className="btn-ghost justify-start" onClick={() => setPage("checkin")}>{t("nav.checkin")}</button>}
        <button className="btn-ghost justify-start" onClick={() => setPage("bills")}>{t("nav.bills")}</button>
        {hasAppointments && <button className="btn-ghost justify-start" onClick={() => setPage("appointments")}>{t("nav.appointments")}</button>}
        {hasStock && <button className="btn-ghost justify-start" onClick={() => setPage("stock")}>{t("nav.stock")}</button>}
        {canEditCatalog && <button className="btn-ghost justify-start" onClick={() => setPage("reports")}>{t("nav.reports")}</button>}
        {canEditCatalog && gstOn && <button className="btn-ghost justify-start" onClick={() => setPage("gst")}>{t("nav.gst")}</button>}
        <button className="btn-ghost justify-start" onClick={() => setPage("messages")}>{t("nav.messages")}</button>
        <button className="btn-ghost justify-start" onClick={() => { setOpenCustomer(null); setPage("customers"); }}>{t("nav.customers", { customers: profile.terminology.customers })}</button>
        {canEditCatalog && <button className="btn-ghost justify-start" onClick={() => setPage("retention")}>{t("nav.retention")}</button>}
        {canEditCatalog && <button className="btn-ghost justify-start" onClick={() => setPage("day")}>{t("nav.dayEnd")}</button>}
        <button className="btn-ghost justify-start" onClick={() => openCatalog({ kind: "none" })}>{t("nav.catalog")}</button>
        {isOwner && <button className="btn-ghost justify-start" onClick={() => setPage("settings")}>{t("nav.settings")}</button>}
        <div className="flex-1" />
        <button className="btn-ghost justify-start text-sm" onClick={() => setPalette(true)}>{t("palette.open")}</button>
        <button className="btn-ghost justify-start" onClick={lock}>{t("nav.lock")}</button>
      </nav>
      <main className="flex-1 space-y-4 overflow-auto p-8">
        {!status.audit_ok && isOwner && <p className="err" role="alert">{t("app.auditBroken")}</p>}
        {notice && isOwner && <p className="err" role="alert">{notice}</p>}
        <p className="text-sm text-slate-500">{t("home.signedInAs", { name: s.name, role: t(`role.${s.role}`) })}</p>
        {page === "billing" && <Billing profile={profile} role={s.role} userId={s.user_id} userName={s.name} />}
        {page === "checkin" && hasCheckin && <CheckIn />}
        {page === "bills" && s.role === "staff" && <MyDay />}
        {page === "bills" && <Bills role={s.role} />}
        {page === "messages" && <Messages canSendAll />}
        {page === "customers" && <Customers key={openCustomer ?? "list"} role={s.role} initial={openCustomer} title={profile.terminology.customers} />}
        {page === "retention" && canEditCatalog && <Retention onOpenCustomer={(id) => { setOpenCustomer(id); setPage("customers"); }} />}
        {page === "day" && canEditCatalog && <DayEnd />}
        {page === "reports" && canEditCatalog && <Reports role={s.role} hasMemberships={hasMemberships} />}
        {page === "appointments" && hasAppointments && <Appointments />}
        {page === "stock" && hasStock && <Stock role={s.role} />}
        {page === "gst" && canEditCatalog && gstOn && <Gst role={s.role} />}
        {page === "catalog" && <Catalog profile={profile} role={s.role} intent={intent} />}
        {page === "settings" && isOwner && <Settings idleSecs={status.idle_timeout_secs} onChanged={refresh} />}
      </main>
      {palette && <CommandPalette commands={commands} onClose={() => setPalette(false)} />}
    </div>
  );
}
