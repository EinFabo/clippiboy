import { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useEngine } from "@/store";
import { Card } from "@/components/ui/Card";
import { Button } from "@/components/ui/Button";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import { useNoticeSlot } from "./NoticePager";
import { openSettings } from "@/lib/settingsLink";
import { driveLabel, spaceCard } from "@/lib/space";

/**
 * The clip drive dropped below its line (5 GB, or ten clips at the current
 * settings — the core decides). Once per drop: "Later" puts this drop away,
 * the next one brings the card back. Deleting frees nothing for 30 days, so
 * emptying Recently deleted is the first thing offered.
 */
export function SpaceNotice() {
  const { lowSpace, trash, clipDir, emptyTrash } = useEngine(
    useShallow((s) => ({
      lowSpace: s.lowSpace,
      trash: s.trash,
      clipDir: s.config.clipDir,
      emptyTrash: s.emptyTrash,
    })),
  );
  const [dismissed, setDismissed] = useState<number | null>(null);
  const [confirming, setConfirming] = useState(false);
  const trashBytes = trash.reduce((sum, t) => sum + t.clip.sizeBytes, 0);
  const card = spaceCard(lowSpace, trashBytes, dismissed, driveLabel(clipDir));
  const { shown, pager } = useNoticeSlot("space", card !== null);
  if (!shown || !card) return null;

  return (
    <Card className="flex items-center gap-4 border-warn/40 bg-warn/10 p-4">
      {pager}
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium text-warn">{card.title}</p>
        <p className="mt-0.5 text-xs text-ink-muted">{card.detail}</p>
      </div>
      {confirming ? (
        <ConfirmDelete
          question={`Delete all ${trash.length} for good?`}
          origin="right"
          confirmLabel="Empty Recently deleted"
          confirmTitle="Delete all of them for good"
          cancelLabel="Keep them"
          onConfirm={() => {
            setConfirming(false);
            void emptyTrash();
          }}
          onCancel={() => setConfirming(false)}
        />
      ) : (
        <>
          {card.empty && (
            <Button size="sm" variant="primary" onClick={() => setConfirming(true)}>
              {card.empty}
            </Button>
          )}
          <Button size="sm" title="Pick another folder for clips" onClick={() => openSettings("storage")}>
            Storage
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setDismissed(lowSpace?.drop ?? null)}>
            Later
          </Button>
        </>
      )}
    </Card>
  );
}
