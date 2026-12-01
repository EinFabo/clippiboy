import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { inTauri } from "./ipc";
import { mockGroups } from "./mock";
import type { GroupLink } from "./types";

// Group links, in the main window only: the console has no use for them.

/** The server's answer for the user's own group links. */
interface GroupList {
  groups: GroupLink[];
  max: number;
}

/**
 * The user's own group links (`clippiboy.com/g/…`), fetched when a screen
 * that shows them opens and after each change. The browser mode keeps a few
 * made up (`mockGroups`).
 */
export const useGroups = create<GroupList & { loaded: boolean; busy: boolean }>(() => ({
  groups: [],
  max: 3,
  loaded: false,
  busy: false,
}));

const mockedGroups = inTauri ? null : mockGroups(window.location.search);

async function groupCall(call: () => Promise<GroupList>): Promise<void> {
  useGroups.setState({ busy: true });
  try {
    const list = await call();
    useGroups.setState({ groups: list.groups, max: list.max, loaded: true });
  } finally {
    useGroups.setState({ busy: false });
  }
}

export const groupsApi = {
  refresh: () =>
    groupCall(() => (mockedGroups ? Promise.resolve(mockedGroups) : invoke<GroupList>("friends_groups"))),
  create: () =>
    groupCall(() =>
      mockedGroups ? Promise.resolve(mockedGroups) : invoke<GroupList>("friends_group_create"),
    ),
  revoke: (code: string) =>
    groupCall(() =>
      mockedGroups ? Promise.resolve(mockedGroups) : invoke<GroupList>("friends_group_revoke", { code }),
    ),
};

/** Joins a group link; the number of new friends comes back. */
export const joinGroup = (code: string) => invoke<number>("friends_group_join", { code });
