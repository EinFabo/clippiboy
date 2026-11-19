import { useShallow } from "zustand/react/shallow";
import { useEngine } from "@/store";
import { Card, SectionTitle } from "@/components/ui/Card";
import { Segmented, Toggle } from "@/components/ui/Controls";
import { useStreamer } from "@/lib/streamer";
import type { StreamerMode } from "@/lib/types";
import { Row, USAGE_HINT } from "./shared";

export function GeneralTab() {
  // `useShallow`, siehe `SourceTrouble`.
  const { config, patchConfig } = useEngine(
    useShallow((s) => ({ config: s.config, patchConfig: s.patchConfig })),
  );
  const streaming = useStreamer((s) => s.active);
  const streamerMode = config.streamerMode ?? "off";

  return (
    <div className="space-y-8">
      <section>
        <SectionTitle title="Behaviour" />
        <Card className="divide-y divide-line">
          <Row label="Start the buffer automatically">
            <Toggle
              checked={config.buffer.autoStart}
              onChange={(autoStart) =>
                patchConfig({ buffer: { ...config.buffer, autoStart } })
              }
            />
          </Row>
          <Row
            label="Only buffer in game"
            hint={
              config.buffer.autoStart
                ? "Starts once a game is in the foreground, stops half a minute after it exits"
                : "Needs automatic start"
            }
          >
            <Toggle
              checked={config.onlyBufferInGame}
              disabled={!config.buffer.autoStart}
              onChange={(onlyBufferInGame) => patchConfig({ onlyBufferInGame })}
            />
          </Row>
          <Row label="Start with Windows" hint="Starts hidden in the tray">
            <Toggle
              checked={config.autoStartWithWindows}
              onChange={(autoStartWithWindows) =>
                patchConfig({ autoStartWithWindows })
              }
            />
          </Row>
          <Row label="Send anonymous usage stats" hint={USAGE_HINT}>
            <Toggle
              checked={config.usageStats && config.usageStatsAsked}
              onChange={(usageStats) => patchConfig({ usageStats, usageStatsAsked: true })}
            />
          </Row>
        </Card>
      </section>
      <section>
        <SectionTitle title="Streaming" />
        <Card className="divide-y divide-line">
          <Row
            label="Streamer mode"
            hint={streamerMode === "automatic" && streaming ? "Active" : undefined}
          >
            <Segmented<StreamerMode>
              value={streamerMode}
              options={[
                { key: "off", label: "Off" },
                { key: "on", label: "On" },
                { key: "automatic", label: <span title="While OBS or Streamlabs runs">Automatic</span> },
              ]}
              onChange={(streamerMode) => patchConfig({ streamerMode })}
            />
          </Row>
        </Card>
      </section>
      {/* Not in the setup and not among the everyday switches (EinFabo,
          2026-10-05): it stays on unless someone goes looking for it. */}
      <section>
        <SectionTitle title="Watermark" />
        <Card className="divide-y divide-line">
          <Row
            label="Watermark"
            hint="ClippiBoy logo in the bottom-left corner of new clips and screenshots"
          >
            <Toggle
              checked={config.watermark}
              onChange={(watermark) => patchConfig({ watermark })}
            />
          </Row>
        </Card>
      </section>
    </div>
  );
}
