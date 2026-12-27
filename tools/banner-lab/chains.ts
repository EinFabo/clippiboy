/** What happens in a chain: a banner by its name, or something the core says. */
export type Act =
  | string
  | { end: true }
  | { recording: number | null }
  /** From now on the clock runs by itself, once a second. */
  | { runs: true }
  | { written: number };

export interface Chain {
  label: string;
  /** Seconds, and what happens then. */
  steps: [number, Act][];
  /** How long to watch. */
  length: number;
}

const written = (from: number): [number, Act][] => [
  [from + 0.5, { written: 0.19 }],
  [from + 1, { written: 0.46 }],
  [from + 1.5, { written: 0.71 }],
  [from + 1.95, { written: 0.94 }],
];

/** The transitions, by name. The numbers can be changed on the page. */
export const CHAINS: Record<string, Chain> = {
  clipQuick: { label: "Clip, saved at once", steps: [[0, "clipSaving"], [0.3, "clipSaved"]], length: 4.6 },
  clipSoon: { label: "Clip, saved while the words come out", steps: [[0, "clipSaving"], [0.8, "clipSaved"]], length: 5.4 },
  clipSlow: { label: "Clip, saving takes 2.2 s", steps: [[0, "clipSaving"], [2.2, "clipSaved"]], length: 6.6 },
  clipFails: { label: "Clip fails", steps: [[0, "clipSaving"], [1.6, "clipFailed"]], length: 8.2 },
  clipQuits: {
    label: "Quitting while a clip is saved",
    steps: [[0, "clipSaving"], [1.5, "clipFinishing"], [3.2, "clipSaved"]],
    length: 7.4,
  },
  shotQuick: { label: "Screenshot", steps: [[0, "shotTaking"], [0.4, "shotSaved"]], length: 5.2 },
  shotSlow: { label: "Screenshot, the picture takes 2.4 s", steps: [[0, "shotTaking"], [2.4, "shotSaved"]], length: 6.6 },
  shotFails: { label: "Screenshot fails", steps: [[0, "shotTaking"], [1.6, "shotFailed"]], length: 8.2 },
  recording: {
    label: "Recording: start, badge, saving, saved",
    steps: [
      [0, "recordingStarted"],
      [0.05, { runs: true }],
      [5.6, "recordingSaving"],
      [5.65, { recording: null }],
      ...written(5.6),
      [8.1, "recordingSaved"],
    ],
    length: 12.4,
  },
  recordingFails: {
    label: "Recording: badge, saving, failed",
    steps: [
      [0, { runs: true }],
      [1, "recordingSaving"],
      [1.05, { recording: null }],
      ...written(1),
      [3.2, "recordingFailed"],
    ],
    length: 10,
  },
  recordingStopsEarly: {
    label: "Recording stopped while its banner stands",
    steps: [
      [0, "recordingStarted"],
      [0.05, { runs: true }],
      [2.2, "recordingSaving"],
      [2.25, { recording: null }],
      ...written(2.2),
      [4.6, "recordingSaved"],
    ],
    length: 9,
  },
  recordingStopsFolding: {
    label: "Recording stopped half way into the badge",
    steps: [
      [0, "recordingStarted"],
      [0.05, { runs: true }],
      [3.7, "recordingSaving"],
      [3.75, { recording: null }],
      ...written(3.7),
      [6.2, "recordingSaved"],
    ],
    length: 10.4,
  },
  clipInRecording: {
    label: "Clip during a recording",
    steps: [[0, { runs: true }], [1, "clipSaving"], [1.4, "clipSaved"]],
    length: 6.4,
  },
  bufferOnOff: { label: "Buffer on, then off", steps: [[0, "bufferOn"], [2.2, "bufferOff"]], length: 6.4 },
  bufferStops: { label: "Buffer runs, then stops by itself", steps: [[0, "bufferOn"], [2, "bufferStopped"]], length: 8.6 },
  twoClips: {
    label: "Two clips in a row",
    steps: [[0, "clipSaving"], [1.4, "clipSaved"], [2.4, "clipSaving"], [4.4, "clipSaved"]],
    length: 8.6,
  },
  shotDuringClip: {
    label: "A screenshot while a clip is saved",
    steps: [[0, "clipSaving"], [1.3, "shotTaking"], [1.7, "shotSaved"], [3.4, "clipSaved"]],
    length: 7.6,
  },
  friendAfterClip: { label: "A friend after a clip", steps: [[0, "clipSaved"], [2.2, "clipOffered"]], length: 5 },
  clipAfterFriend: { label: "A clip after a friend", steps: [[0, "clipOffered"], [1.6, "clipSaving"], [2, "clipSaved"]], length: 5 },
  friends: {
    label: "One friend after the other",
    steps: [[0, "friendOnline"], [1.4, "clipOffered"], [3, "clipArrived"]],
    length: 6,
  },
  markerInClip: { label: "A marker after a clip", steps: [[0, "clipSaved"], [1.8, "momentMarked"]], length: 5 },
  warningOverFriend: { label: "A warning over a friend", steps: [[0, "clipArrived"], [1.4, "audioMissing"]], length: 4 },
  warningInBuild: { label: "A warning into a build-up", steps: [[0, "bufferOn"], [0.45, "driveFull"]], length: 4 },
  clipOverWarning: { label: "A clip over a warning", steps: [[0, "audioMissing"], [1.2, "clipSaving"], [1.5, "clipSaved"]], length: 5 },
  inTheExit: { label: "The next one comes during an exit", steps: [[0, "clipSaved"], [3.72, "shotTaking"], [4, "shotSaved"]], length: 7 },
  noResult: { label: "The result is switched off", steps: [[0, "clipSaving"], [2, { end: true }]], length: 3.4 },
  storm: {
    label: "Everything at once",
    steps: [
      [0, "clipSaving"],
      [0.3, "clipOffered"],
      [0.45, "shotTaking"],
      [0.7, "momentMarked"],
      [0.9, "bufferOff"],
      [1, "clipSaved"],
      [1.15, "audioMissing"],
      [1.3, "friendOnline"],
      [1.36, "bufferOn"],
    ],
    length: 5,
  },
};
