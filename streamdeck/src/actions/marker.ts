import {
	action,
	type KeyAction,
	type KeyDownEvent,
	type KeyUpEvent,
	type WillDisappearEvent,
} from "@elgato/streamdeck";

import { type Status } from "../client.js";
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
	/** Keys whose hold already sent the clip, until they are let go. */
	readonly #held = new Set<string>();

	override onKeyDown(ev: KeyDownEvent): void {
		const key = ev.action;
		this.#cancel(key.id);
		this.#held.delete(key.id);
		this.#timers.set(
			key.id,
			setTimeout(() => {
				this.#timers.delete(key.id);
				this.#held.add(key.id);
				// The answer can take up to five seconds while ClippiBoy waits
				// for the end of the range: say it is working meanwhile.
				void key.setTitle("…").then(() => this.press(key, "/v1/marker/clip"));
			}, HOLD_MS),
		);
	}

	override async onKeyUp(ev: KeyUpEvent): Promise<void> {
		const key = ev.action;
		const held = this.#held.delete(key.id);
		this.#cancel(key.id);
		if (onRelease(held) === "marker") {
			await this.press(key, "/v1/marker");
		}
	}

	override onWillDisappear(ev: WillDisappearEvent): void {
		this.#cancel(ev.action.id);
		this.#held.delete(ev.action.id);
		super.onWillDisappear(ev);
	}

	protected override async draw(key: KeyAction, status: Status | null): Promise<void> {
		await key.setTitle(markerLabel(status));
	}

	#cancel(id: string): void {
		clearTimeout(this.#timers.get(id));
		this.#timers.delete(id);
	}
}
