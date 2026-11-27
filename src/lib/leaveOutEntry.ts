import type { MenuEntry } from "@/components/ui/Menu";
import type { AppConfig } from "./types.ts";

/**
 * The switch at the top of the share list: what goes public (links, Copy for
 * Discord, the channel post) is shown in plain sight, where it goes out from.
 * A still has no sound to leave out.
 */
export function leaveOutEntries(
  screenshot: boolean,
  leaveOut: boolean,
  patch: (change: Partial<AppConfig>) => void,
): MenuEntry[] {
  if (screenshot) return [];
  return [
    {
      kind: "item",
      label: "Leave out voice chat",
      checked: leaveOut,
      onSelect: () => patch({ publicMuteVoice: !leaveOut }),
    },
    { kind: "separator" },
  ];
}
