import { useCallback, useEffect, useRef, useState } from "react";
import type { Profile } from "@revisit/core";
import { api, errorMessage, type AppStatus, type LoginResult } from "./api";
import { t } from "./i18n";
import { Lock, Recover } from "./screens/Lock";
import { OwnerSetup } from "./screens/OwnerSetup";
import { Settings } from "./screens/Settings";

type Page = "home" | "settings";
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
  const [page, setPage] = useState<Page>("home");
  const lastBeat = useRef(0);

  const refresh = useCallback(async () => {
    try {
      const s = await api.status();
      if (s.state === "fatal") return setFatal(s.message);
      setStatus((prev) => {
        if (prev?.session && !s.session) {
          setSessionKey((k) => k + 1); // auto-locked by backend
          setPage("home");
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
    window.addEventListener("keydown", onActivity);
    window.addEventListener("pointerdown", onActivity);
    return () => {
      clearInterval(poll);
      window.removeEventListener("keydown", onActivity);
      window.removeEventListener("pointerdown", onActivity);
    };
  }, [refresh]);

  const signedIn = (r: LoginResult) => {
    setSessionKey((k) => k + 1);
    setPage("home");
    setNotice(r.lockouts_since_last_owner_login > 0 ? t("app.lockouts", { count: r.lockouts_since_last_owner_login }) : null);
    refresh();
  };

  const lock = async () => {
    await api.logout().catch(() => {});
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

  if (!status.setup_complete) return <OwnerSetup onDone={refresh} />;

  if (!status.session) {
    return recovering ? (
      <Recover onDone={(msg) => { setRecovering(false); setNotice(msg || null); }} />
    ) : (
      <>
        {notice && <p className="mx-auto mt-4 max-w-2xl rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{notice}</p>}
        <Lock key={sessionKey} onSignedIn={signedIn} onForgot={() => setRecovering(true)} />
      </>
    );
  }

  const s = status.session;
  const isOwner = s.role === "owner";
  return (
    <div className="flex h-full" key={sessionKey}>
      <nav className="flex w-56 flex-col gap-1 bg-white p-4 shadow-sm dark:bg-slate-800">
        <div className="mb-4 font-semibold text-accent">{profile.productName}</div>
        <button className="btn-ghost justify-start" onClick={() => setPage("home")}>{t("nav.home")}</button>
        {isOwner && <button className="btn-ghost justify-start" onClick={() => setPage("settings")}>{t("nav.settings")}</button>}
        <div className="flex-1" />
        <button className="btn-ghost justify-start" onClick={lock}>{t("nav.lock")}</button>
      </nav>
      <main className="flex-1 space-y-4 overflow-auto p-8">
        {!status.audit_ok && isOwner && <p className="err" role="alert">{t("app.auditBroken")}</p>}
        {notice && isOwner && <p className="err" role="alert">{notice}</p>}
        <p className="text-slate-500">{t("home.signedInAs", { name: s.name, role: t(`role.${s.role}`) })}</p>
        {page === "home" && (
          <div className="card">
            <p>{t("home.comingSoon", { customers: profile.terminology.customers })}</p>
          </div>
        )}
        {page === "settings" && isOwner && <Settings idleSecs={status.idle_timeout_secs} onChanged={refresh} />}
      </main>
    </div>
  );
}
