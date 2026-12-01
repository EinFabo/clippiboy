-- Group links (clippiboy.com/g/<code>, groups.ts): whoever joins one becomes
-- friends with everyone in it. A link lives seven days (`expires_at`); its
-- owner may have three at once and can take one back, which deletes its row.
-- The hourly cron deletes links whose time is up. Members are kept only for
-- the link's life — they go with it, and with their account; the friendships
-- a link made stay as any other.
CREATE TABLE group_links (
  code TEXT PRIMARY KEY,
  owner TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
CREATE INDEX group_links_owner ON group_links(owner);
CREATE INDEX group_links_expires ON group_links(expires_at);

-- Who joined which link and when, the owner first (at `created_at`).
CREATE TABLE group_members (
  code TEXT NOT NULL REFERENCES group_links(code) ON DELETE CASCADE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  joined_at INTEGER NOT NULL,
  PRIMARY KEY (code, user_id)
) WITHOUT ROWID;
CREATE INDEX group_members_user ON group_members(user_id);
