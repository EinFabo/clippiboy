import { useState } from "react";
import { useEngine } from "@/store";
import { Card } from "@/components/ui/Card";
import { Button } from "@/components/ui/Button";
import { useNoticeSlot } from "./NoticePager";
import { UpdateProgressBar, updateProgressText } from "./UpdateProgress";
import { whatsNew } from "@/lib/whatsNew";

/**
 * A newer version is out — said on every page, not only in the settings.
 *
 * The check used to report only to the settings page, which is never open when
 * ClippiBoy comes up hidden in the tray at boot. So a release went unnoticed
 * until somebody went looking. Nothing installs by itself: that ends the app
 * and the buffer with it, so the click stays with the user.
 */
export function UpdateNotice() {
  const update = useEngine((s) => s.update);
  // "Later" holds for this version and this session. The hourly check keeps
  // reporting the same version, and it should not come straight back.
  const [dismissed, setDismissed] = useState<string | null>(null);
  const progress = useEngine((s) => s.updateProgress);
  const installUpdate = useEngine((s) => s.installUpdate);
  const [error, setError] = useState<string | null>(null);
  const installing = progress !== null;
  const [open, setOpen] = useState(false);

  const wants = !!update && dismissed !== update.version;
  const { shown, pager } = useNoticeSlot("update", wants);
  if (!update || !shown) return null;
  const changes = whatsNew(update.notes);

  const install = async () => {
    setError(null);
    try {
      // Does not come back: Windows quits the app and starts the installer.
      await installUpdate();
    } catch (err) {
      setError(String(err));
    }
  };

  return (
    <Card className="flex items-center gap-4 border-accent/40 bg-accent/10 p-4">
      {pager}
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium text-ink">
          ClippiBoy {update.version} is available
        </p>
        <p className="mt-0.5 text-xs text-ink-muted">
          {progress
            ? updateProgressText(progress)
            : (error ??
              `You have ${update.currentVersion}. Updating quits ClippiBoy — a running buffer is stopped first.`)}
        </p>
        {progress && <UpdateProgressBar progress={progress} />}
        {changes.length > 0 && !progress && (
          <>
            <button
              type="button"
              aria-expanded={open}
              onClick={() => setOpen((o) => !o)}
              className="mt-1.5 text-xs font-medium text-accent hover:underline"
            >
              What's new {open ? "‹" : "›"}
            </button>
            {open && (
              <ul className="mt-1.5 list-disc space-y-0.5 pl-4 text-xs text-ink-muted">
                {changes.map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            )}
          </>
        )}
      </div>
      <Button
        size="sm"
        variant="ghost"
        disabled={installing}
        onClick={() => setDismissed(update.version)}
      >
        Later
      </Button>
      <Button size="sm" variant="primary" disabled={installing} onClick={install}>
        {installing ? "Installing …" : "Update now"}
      </Button>
    </Card>
  );
}
