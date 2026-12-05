import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useEngine } from "@/store";
import { Card } from "@/components/ui/Card";
import { Button } from "@/components/ui/Button";
import { Toggle } from "@/components/ui/Controls";
import { api, inTauri } from "@/lib/ipc";
import { cn } from "@/lib/cn";
import { streamDeckSummary } from "@/lib/settingsSummary";
import { Row, SettingsGroup } from "./shared";

/**
 * The local port the Stream Deck plugin presses the buttons through.
 *
 * Nothing here normally needs touching: the app hands port and token to the
 * plugin through a file of its own, and both run on this machine under this
 * user. It is in the settings for the two cases where that is not enough — the
 * port is already taken, or the token got out and should stop working.
 */
export function StreamDeck() {
  const { config, patchConfig, regenerateControlToken } = useEngine(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      regenerateControlToken: s.regenerateControlToken,
    })),
  );
  const control = config.control;
  // Only while it is being typed: an empty field or a half-typed "4" must not
  // travel to the core as a port.
  const [port, setPort] = useState(String(control.port));
  const [shown, setShown] = useState(false);
  const [copied, setCopied] = useState(false);
  // The token changes with every start of ClippiBoy, and the store's copy of
  // the config can be older than this start: read it fresh.
  const [token, setToken] = useState(control.token);

  useEffect(() => {
    if (!inTauri) return;
    let alive = true;
    api.getConfig().then((c) => alive && setToken(c.control.token)).catch(() => {});
    return () => {
      alive = false;
    };
  }, [control.token]);

  useEffect(() => setPort(String(control.port)), [control.port]);

  const commitPort = () => {
    const wanted = Number(port);
    if (!Number.isInteger(wanted) || wanted < 1024 || wanted > 65535) {
      setPort(String(control.port));
      return;
    }
    if (wanted !== control.port) {
      patchConfig({ control: { ...control, port: wanted } });
    }
  };

  const copy = async () => {
    if (!inTauri) return;
    const current = (await api.getConfig()).control.token;
    setToken(current);
    await api.clipboardWriteText(current);
    setCopied(true);
    setTimeout(() => setCopied(false), 1600);
  };

  return (
    <>
      <Card className="divide-y divide-line">
        <SettingsGroup
          title="Stream Deck"
          storageKey="hotkeys.streamdeck"
          summary={streamDeckSummary(control.enabled, control.port)}
        >
          <Row
            label="Allow the Stream Deck"
            hint="Save a clip, mark a moment, take a screenshot and switch the buffer from a key — with the buffer level on it"
          >
            <Toggle
              checked={control.enabled}
              onChange={(enabled) => patchConfig({ control: { ...control, enabled } })}
            />
          </Row>
          <Row
            label="Port"
            hint="Only worth changing when something else already holds this one"
          >
            <input
              aria-label="Port"
              value={port}
              disabled={!control.enabled}
              inputMode="numeric"
              onChange={(e) => setPort(e.target.value)}
              onBlur={commitPort}
              onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
              className={cn(
                "w-24 rounded-inner border border-line bg-transparent px-2 py-1.5 text-right font-mono text-sm outline-none",
                "transition-colors hover:border-line-strong focus:border-line-strong focus:bg-elevated",
                "disabled:opacity-40",
              )}
            />
          </Row>
          <Row
            label="Token"
            hint="Changes every time ClippiBoy starts — the plugin picks it up by itself"
          >
            <div className="flex items-center gap-2">
              <code className="max-w-[15rem] truncate font-mono text-xs text-ink-muted">
                {shown ? token : "•".repeat(18)}
              </code>
              <Button size="sm" variant="ghost" onClick={() => setShown(!shown)}>
                {shown ? "Hide" : "Show"}
              </Button>
              <Button size="sm" onClick={copy} disabled={!token}>
                {copied ? "Copied" : "Copy"}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={regenerateControlToken}
              >
                New
              </Button>
            </div>
          </Row>
        </SettingsGroup>
      </Card>
      <p className="mt-3 text-xs text-ink-faint">
        The port listens on this machine only and answers nothing without the
        token — it opens nothing towards the network. The plugin is at{" "}
        <span className="font-mono">github.com/EinFabo/clippiboy</span> under
        Releases; a new token takes effect at once, and the plugin on this
        machine picks it up by itself.
      </p>
    </>
  );
}
