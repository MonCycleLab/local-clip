// UiState from Rust (plan §5.6) and the panel's pure display logic. Kept
// free of Svelte and Tauri so vitest can cover it (plan §9 TC).

export type Platform = "macos" | "windows" | "android" | "ios" | "linux" | "cli" | string;

export type Status =
  | "starting"
  | "waiting_for_devices"
  | "syncing"
  | "paused"
  | "no_network"
  | "error";

export interface Device {
  id: string;
  name: string;
  platform: Platform;
  is_self: boolean;
  needs_update: boolean;
}

export interface RecentItem {
  id: string;
  kind: "text" | "image";
  text_preview?: string;
  thumb_data_url?: string;
  width?: number;
  height?: number;
  bytes?: number;
  source: { name: string; platform: Platform; is_self: boolean };
  at_ms: number;
  recopy_available: boolean;
}

export interface UiState {
  phase: "empty" | "joined";
  status: Status;
  app_version: string;
  device: { id: string; name: string; platform: Platform };
  group_code: string | null;
  devices: Device[];
  syncing_count: number;
  incompatible_notice: string | null;
  recent: RecentItem[];
  clipboard_permission: "ok" | "needs_allow" | "denied" | "not_applicable";
  clipboard_action: "allow" | "open_settings" | null;
  /** Secondary "Try again" next to Open System Settings (after Allow access). */
  clipboard_retry: boolean;
  autostart: boolean;
  banner: { kind: "error" | "warning" | "info"; code: string; message: string } | null;
  toast: { id: number; kind: "warning" | "error"; message: string } | null;
}

/** "Just now", "4 min", "2 h", then a date. Local clock only (D25). */
export function relativeTime(atMs: number, nowMs: number): string {
  const s = Math.max(0, Math.floor((nowMs - atMs) / 1000));
  if (s < 60) return "Just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h} h`;
  const d = new Date(atMs);
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Digits from typed or pasted text, at most 6 ("427 315" -> "427315"). */
export function codeDigits(input: string): string {
  return input.replace(/\D/g, "").slice(0, 6);
}

/** "427315" -> "427 315" for display. */
export function formatCode(code: string): string {
  return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

/** Group card line: count includes this device. */
export function syncLine(status: Status, syncingCount: number): string {
  switch (status) {
    case "no_network":
      return "Waiting for Wi‑Fi";
    case "waiting_for_devices":
      return "Waiting for devices in this group";
    case "starting":
      return "Starting…";
    case "paused":
      return "Sync paused";
    case "error":
      return "Not syncing";
    default:
      return `${syncingCount} ${syncingCount === 1 ? "device" : "devices"} syncing`;
  }
}

export function pillLabel(status: Status): string {
  switch (status) {
    case "syncing":
      return "Syncing";
    case "paused":
      return "Paused";
    case "no_network":
      return "No network";
    case "waiting_for_devices":
      return "Waiting for devices";
    case "starting":
      return "Starting";
    case "error":
      return "Error";
  }
}

export function platformLabel(p: Platform): string {
  switch (p) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "android":
      return "Android";
    case "ios":
      return "iOS";
    case "linux":
      return "Linux";
    case "cli":
      return "CLI";
    case "":
      return "Unknown";
    default:
      return p;
  }
}

/** Second line of a device row. */
export function deviceSubtitle(d: Device): string {
  return d.needs_update ? `${platformLabel(d.platform)} · Needs update` : platformLabel(d.platform);
}

/** Second line of a recent item. */
export function recentMeta(item: RecentItem, nowMs: number): string {
  if (!item.recopy_available) return "Too large to copy again";
  const parts = [item.source.name];
  if (item.kind === "image" && item.width && item.height) {
    parts.push(`${item.width.toLocaleString("en-US")} × ${item.height.toLocaleString("en-US")}`);
  }
  parts.push(relativeTime(item.at_ms, nowMs));
  return parts.join(" · ");
}

/** "This Mac" / "This PC" in the group dialogs (§7.6). */
export function thisMachine(platform: Platform): string {
  return platform === "windows" ? "This PC" : "This Mac";
}

/** What a failed join shows under the code input (§7.6.3). */
export function joinError(code: string): string {
  switch (code) {
    case "already_in_group":
      return "You're already in this group.";
    case "invalid_code":
      return "Enter the 6-digit code.";
    case "busy":
      return "Still switching. Try again in a moment.";
    default:
      return "Couldn't join. Try again.";
  }
}
