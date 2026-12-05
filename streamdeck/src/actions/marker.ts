import streamDeck, {
	action,
	type KeyAction,
	type KeyDownEvent,
	type KeyUpEvent,
	type WillDisappearEvent,
} from "@elgato/streamdeck";

import { clippiboy, type Status } from "../client.js";
import { HOLD_MS, onRelease } from "../hold.js";
import { ClippiBoyKey } from "../keys.js";
import { markerLabel } from "../labels.js";

/**
 * Marks a moment in the replay buffer, to cut around later in ClippiBoy's
 * console — the same as the "Mark moment" hotkey. Held for half a second, it
 * saves the clip around the newest marker straight away instead: 15 seconds
 * before to 5 after, as the console would.
 *
 * The key shows how many markers stand and how long ago the last was set, so a
 * glance at the deck tells whether the tap took.
 */
@action({ UUID: "com.einfabo.clippiboy.marker" })
export class MarkMoment extends ClippiBoyKey {
	/** The hold timer per pressed key; gone once it fired or the key came up. */
	readonly #timers = new Map<string, ReturnType<typeof setTimeout>>();
	/** Keys whose hold sent the clip and has no answer yet: they show "…" meanwhile. */
	readonly #busy = new Set<string>();

	override onKeyDown(ev: KeyDownEvent): void {
		const key = ev.action;
		this.#cancel(key.id);
		this.#timers.set(
			key.id,
			setTimeout(() => {
				this.#timers.delete(key.id);
				void this.#saveAroundMarker(key);
			}, HOLD_MS),
		);
	}

	override async onKeyUp(ev: KeyUpEvent): Promise<void> {
		const key = ev.action;
		const pending = this.#timers.has(key.id);
		this.#cancel(key.id);
		if (onRelease(pending) === "marker") {
			await this.press(key, "/v1/marker");
		}
	}

	override onWillDisappear(ev: WillDisappearEvent): void {
		this.#cancel(ev.action.id);
		super.onWillDisappear(ev);
	}

	protected override async draw(key: KeyAction, status: Status | null): Promise<void> {
		await key.setTitle(markerLabel(status, this.#busy.has(key.id)));
	}

	/**
	 * The hold: the clip around the newest marker. The answer can take up to
	 * five seconds while ClippiBoy waits for the end of the range, and "…"
	 * says it is working meanwhile. Called from a timer, so nothing may throw
	 * out of it: an unhandled rejection would end the plugin.
	 */
	async #saveAroundMarker(key: KeyAction): Promise<void> {
		this.#busy.add(key.id);
		try {
			await key.setTitle("…");
			await this.press(key, "/v1/marker/clip");
		} catch (error) {
			streamDeck.logger.warn(`clip around marker: ${String(error)}`);
		} finally {
			this.#busy.delete(key.id);
			await this.draw(key, clippiboy.status).catch(() => undefined);
		}
	}

	#cancel(id: string): void {
		clearTimeout(this.#timers.get(id));
		this.#timers.delete(id);
	}
}
