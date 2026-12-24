// The volume of a player: the slider, the speaker button and the keys. Both
// players (the app's and the console's) run it, so it is one reducer.

export interface VolumeState {
  /** What the slider stands at while not muted, 0–1. */
  volume: number;
  muted: boolean;
  /** The volume to come back to when unmuting from 0. */
  last: number;
}

export type VolumeAction = { set: number } | { toggle: true } | { nudge: number };

export const VOLUME_START: VolumeState = { volume: 1, muted: false, last: 1 };

/** What plays (and what the slider shows): 0 while muted. */
export function heard(state: VolumeState): number {
  return state.muted ? 0 : state.volume;
}

const clamp = (value: number) => Math.min(1, Math.max(0, value));

/**
 * The next state. Dragging to 0 mutes; the speaker button (or M) after that
 * brings back the volume from before — a drag passes through near-silent
 * values on its way down, so anything under 10 % comes back as full. A key
 * step starts from what is heard and unmutes when it goes up.
 */
export function volumeAfter(state: VolumeState, action: VolumeAction): VolumeState {
  if ("set" in action) {
    // A slider never sends NaN, but a NaN here would silence the player for good.
    if (!Number.isFinite(action.set)) return state;
    const volume = clamp(action.set);
    return volume === 0 ? { ...state, volume: 0, muted: true } : { volume, muted: false, last: volume };
  }
  if ("nudge" in action) {
    if (!Number.isFinite(action.nudge)) return state;
    // Rounded so ten steps from 0 land on 1, not 0.9999999999999999.
    return volumeAfter(state, { set: Math.round((heard(state) + action.nudge) * 100) / 100 });
  }
  if (state.muted || state.volume === 0) {
    const volume = state.volume > 0 ? state.volume : state.last >= 0.1 ? state.last : 1;
    return { volume, muted: false, last: volume };
  }
  return { ...state, muted: true, last: state.volume };
}
