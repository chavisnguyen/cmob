/* eslint-disable react-refresh/only-export-components */
import { useEffect, useState, type ReactElement } from "react";
import {
  loadLocalNotificationPrefs,
  saveLocalNotificationPrefs,
  subscribeLocalNotificationPrefs,
  type LocalNotificationPrefs,
} from "../../notifications/localPrefs";
import { pushManager } from "../../notifications/pushManager";
import {
  fetchPushPreferences,
  isGatewayConnected,
  savePushPreferences,
} from "../../state/gatewayActions";
import { haptic } from "../../native/haptics";

/** Gateway categories (`PUSH_CATEGORIES` in push.rs) with labels. */
export const PUSH_CATEGORY_LABELS: Record<string, string> = {
  "needs-permission": "Agent needs approval",
  "turn-finished": "Agent finished a turn",
  "agent-error": "Agent encountered an error",
  "cmux-dialog": "Agent shows a startup dialog",
};

export const PUSH_CATEGORY_DESCRIPTIONS: Record<string, string> = {
  "needs-permission": "Alert when an agent is waiting for tool or terminal approval",
  "turn-finished": "Alert when an autonomous agent completes its response",
  "agent-error": "Alert when a session command fails or exits with an error",
  "cmux-dialog": "Alert when a cmux modal dialog opens requiring interaction",
};

/** Adds or removes `category` from the muted list; returns a new sorted list. */
export function toggleMuted(
  muted: readonly string[],
  category: string,
  enabled: boolean,
): string[] {
  const set = new Set(muted);
  if (enabled) set.delete(category);
  else set.add(category);
  return [...set].sort();
}

/** Per-category Web Push opt-outs and local in-app/browser notification toggles. */
export function NotificationPrefs(): ReactElement {
  const [endpoint, setEndpoint] = useState<string | null>(null);
  const [categories, setCategories] = useState<string[]>([]);
  const [muted, setMuted] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [localPrefs, setLocalPrefs] = useState<LocalNotificationPrefs>(() =>
    loadLocalNotificationPrefs(),
  );

  useEffect(() => {
    return subscribeLocalNotificationPrefs(setLocalPrefs);
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const ep = await pushManager.getEndpoint();
      if (cancelled || !ep || !isGatewayConnected()) return;
      try {
        const resp = await fetchPushPreferences(ep);
        if (cancelled) return;
        setEndpoint(ep);
        setCategories(resp.categories);
        setMuted(resp.muted_categories);
      } catch {
        // not registered with this host yet: push section stays hidden
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const changePushCategory = async (category: string, enabled: boolean) => {
    if (!endpoint) return;
    haptic("light");
    const next = toggleMuted(muted, category, enabled);
    setMuted(next); // optimistic
    setError(null);
    try {
      const resp = await savePushPreferences(endpoint, next);
      setMuted(resp.muted_categories);
    } catch {
      setMuted(muted);
      setError("Could not save the preference.");
    }
  };

  const updateLocalPref = (key: keyof LocalNotificationPrefs, value: boolean) => {
    haptic("light");
    const next = { ...localPrefs, [key]: value };
    setLocalPrefs(next);
    saveLocalNotificationPrefs(next);
  };

  return (
    <div className="space-y-5">
      {endpoint && (
        <section className="space-y-2">
          <h3 className="text-[13px] font-medium text-muted">Lock-screen alerts</h3>
          <div className="divide-y divide-line-strong/60">
            {categories.map((c) => (
              <label
                key={c}
                className="flex items-center justify-between gap-3 min-h-[52px] py-2 cursor-pointer"
              >
                <div className="min-w-0 flex-1">
                  <div className="text-[14px] text-fg">{PUSH_CATEGORY_LABELS[c] ?? c}</div>
                  {PUSH_CATEGORY_DESCRIPTIONS[c] && (
                    <div className="text-[12px] text-dim mt-0.5">
                      {PUSH_CATEGORY_DESCRIPTIONS[c]}
                    </div>
                  )}
                </div>
                <input
                  type="checkbox"
                  checked={!muted.includes(c)}
                  onChange={(e) => void changePushCategory(c, e.target.checked)}
                  className="w-5 h-5 rounded accent-accent cursor-pointer shrink-0"
                />
              </label>
            ))}
          </div>
          {error && <p className="text-[12px] text-status-err">{error}</p>}
        </section>
      )}

      <section className="space-y-2">
        <h3 className="text-[13px] font-medium text-muted">While the app is open</h3>
        <div className="divide-y divide-line-strong/60">
          {[
            {
              key: "inAppToast" as const,
              label: "Banners in the app",
              desc: "When an agent needs you",
            },
            {
              key: "desktopBrowserNotif" as const,
              label: "Browser alerts",
              desc: "When this app is in the background",
            },
            {
              key: "suppressWhileViewing" as const,
              label: "Quiet for the open tab",
              desc: "No alerts for the tab you are looking at",
            },
          ].map(({ key, label, desc }) => (
            <label
              key={key}
              className="flex items-center justify-between gap-3 min-h-[52px] py-2 cursor-pointer"
            >
              <div className="min-w-0 flex-1">
                <div className="text-[14px] text-fg">{label}</div>
                <div className="text-[12px] text-dim mt-0.5">{desc}</div>
              </div>
              <input
                type="checkbox"
                checked={localPrefs[key]}
                onChange={(e) => updateLocalPref(key, e.target.checked)}
                className="w-5 h-5 rounded accent-accent cursor-pointer shrink-0"
              />
            </label>
          ))}
        </div>
      </section>
    </div>
  );
}
