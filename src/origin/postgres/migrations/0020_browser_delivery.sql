-- Application capabilities, never native LINK keys. Single-file tickets allow
-- repeated ranges; archive tickets are consumed once before preparation.
CREATE TABLE mx_workspace.file_browser_tickets (
 uid UUID PRIMARY KEY,actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
 auth_version BIGINT NOT NULL,ids JSONB NOT NULL CHECK(jsonb_typeof(ids)='array'),
 archive BOOLEAN NOT NULL,expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX origin_browser_ticket_expiry ON mx_workspace.file_browser_tickets(expires_at);
