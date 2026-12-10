/**
 * Typed wrappers for the Rust commands. The UI never decides anything that
 * matters for security: every call is re-checked in the backend.
 */
import { invoke } from "@tauri-apps/api/core";
import type { Profile } from "@revisit/core";

export type Role = "owner" | "manager" | "staff";
export interface SessionInfo { user_id: number; name: string; role: Role }
export interface AppStatus {
  business_type: string;
  setup_complete: boolean;
  session: SessionInfo | null;
  idle_timeout_secs: number;
  audit_ok: boolean;
}
export type StatusOut = ({ state: "ready" } & AppStatus) | { state: "fatal"; code: string; message: string };
export interface UserSummary { id: number; name: string; role: Role; active: boolean }
export interface OwnerSetupChallenge { recovery_key: string; confirm_group: number }
export interface LoginResult { session: SessionInfo; lockouts_since_last_owner_login: number }
export interface AuditReport { ok: boolean; entries_checked: number; broken_at: number | null; reason: string | null }

export interface ApiError { code: string; message: string }

export function isApiError(e: unknown): e is ApiError {
  return typeof e === "object" && e !== null && "code" in e && "message" in e;
}
export function errorMessage(e: unknown): string {
  return isApiError(e) ? e.message : "Something went wrong. Please try again.";
}

export const api = {
  status: () => invoke<StatusOut>("app_status"),
  profile: () => invoke<Profile>("business_profile"),
  loginUsers: () => invoke<UserSummary[]>("login_users"),
  beginOwnerSetup: (name: string, secret: string) => invoke<OwnerSetupChallenge>("begin_owner_setup", { name, secret }),
  completeOwnerSetup: (group: string) => invoke<SessionInfo>("complete_owner_setup", { group }),
  cancelOwnerSetup: () => invoke<void>("cancel_owner_setup"),
  login: (userId: number, secret: string) => invoke<LoginResult>("login", { userId, secret }),
  logout: () => invoke<void>("logout"),
  heartbeat: () => invoke<boolean>("heartbeat"),
  reauth: (secret: string) => invoke<void>("reauth", { secret }),
  resetOwnerSecret: (recoveryKey: string, newSecret: string) =>
    invoke<void>("reset_owner_secret", { recoveryKey, newSecret }),
  listUsers: () => invoke<UserSummary[]>("list_users"),
  createUser: (name: string, role: Role, secret: string) => invoke<UserSummary>("create_user", { name, role, secret }),
  setUserActive: (userId: number, active: boolean) => invoke<void>("set_user_active", { userId, active }),
  setIdleTimeout: (secs: number) => invoke<void>("set_idle_timeout", { secs }),
  verifyAuditLog: () => invoke<AuditReport>("verify_audit_log"),
};
