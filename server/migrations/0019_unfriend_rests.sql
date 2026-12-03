-- A pair whose friendship was just ended stays apart for group links for ten
-- minutes (`UNFRIEND_REST_MS` in groups.ts): someone removed must not come
-- straight back by joining the remover's link. Only a group join reads it — a
-- direct request still goes, since it needs the other's yes anyway. One row
-- per pair, the smaller id first, as in friendships; the hourly cron deletes
-- rows whose time is up, and an account's rows go with it.
CREATE TABLE unfriend_rests (
  user_a TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  user_b TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  ends_at INTEGER NOT NULL,
  PRIMARY KEY (user_a, user_b),
  CHECK (user_a < user_b)
) WITHOUT ROWID;
