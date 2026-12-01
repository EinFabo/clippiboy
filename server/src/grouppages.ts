// The pages of a group link: clippiboy.com/g/<code> and its "Join" click
// (/g/<code>/join). The click leaves the group cookie for the whole domain;
// the sign-in callback on api.clippiboy.com reads it (index.ts), and "Open
// ClippiBoy" hands the code to an app that is signed in already. The site
// proxy forwards both paths here.

import { groupCookie, ownClick, signGroupTicket } from "./invite";
import { inviteSecret } from "./invitepages";
import { PAGE_ORIGIN } from "./links";
import { normalizeGroupCode } from "./groups";
import { renderGroup, type GroupData } from "./page";

export interface GroupRow {
  code: string;
  owner: string;
  created_at: number;
  expires_at: number;
  owner_banned: number;
  members: number;
}

/** A link still open — not expired, its owner not suspended — or null. */
export async function openGroup(db: D1Database, code: string, now: number): Promise<GroupRow | null> {
  return db
    .prepare(
      `SELECT g.code, g.owner, g.created_at, g.expires_at, (u.banned_at IS NOT NULL) AS owner_banned,
              (SELECT COUNT(*) FROM group_members m WHERE m.code = g.code) AS members
         FROM group_links g JOIN users u ON u.id = g.owner
        WHERE g.code = ? AND g.expires_at > ? AND u.banned_at IS NULL`,
    )
    .bind(code, now)
    .first<GroupRow>();
}

function html(data: Omit<GroupData, "site">, status = 200, cookie?: string): Response {
  const headers = new Headers({
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store",
    // A button that leaves a cookie must not be clicked through someone else's frame.
    "Content-Security-Policy": "frame-ancestors 'none'",
    // The code is in the address: it goes to no other site.
    "Referrer-Policy": "no-referrer",
  });
  if (cookie) headers.set("Set-Cookie", cookie);
  return new Response(renderGroup({ site: PAGE_ORIGIN, ...data }), { status, headers });
}

const INVALID: Omit<GroupData, "site"> = { state: "invalid", members: 0, join: null, open: null };

/**
 * clippiboy.com/g/<code>, and /g/<code>/join behind its button. A link that
 * has run out, was taken back, or whose owner is suspended reads as one that
 * never was. The click counts only on our own page (`ownClick`): another
 * site sending a visitor to /join must not plant a ticket.
 */
export async function groupPage(request: Request, env: Env, rawCode: string, join: boolean): Promise<Response> {
  const code = normalizeGroupCode(rawCode);
  const secret = inviteSecret(env);
  const group = code && secret ? await openGroup(env.DB, code, Date.now()) : null;
  if (!group || !secret) return html(INVALID, 404);
  const self = `${PAGE_ORIGIN}/g/${group.code}`;
  if (!join) return html({ state: "group", members: group.members, join: `${self}/join`, open: null });
  if (!ownClick(request.url, request.headers.get("Sec-Fetch-Site"), request.headers.get("Referer"), PAGE_ORIGIN)) {
    return new Response(null, { status: 303, headers: { Location: self, "Cache-Control": "no-store" } });
  }
  const ticket = await signGroupTicket(secret, group.code, Date.now());
  return html(
    { state: "joining", members: group.members, join: null, open: `clippiboy://group?code=${group.code}` },
    200,
    groupCookie(ticket),
  );
}
