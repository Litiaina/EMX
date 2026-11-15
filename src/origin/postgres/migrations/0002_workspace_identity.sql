-- Application identities remain separate from internal storage authority.
CREATE SCHEMA mx_workspace;
CREATE TABLE mx_workspace.users (
    uid TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL CHECK(password_hash LIKE '$argon2id$%'),
    name TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    access_level BIGINT NOT NULL CHECK(access_level BETWEEN 0 AND 3),
    totp_secret TEXT,
    totp_pending_secret TEXT,
    totp_pending_created_at BIGINT,
    auth_version BIGINT NOT NULL DEFAULT 1 CHECK(auth_version>0)
);
CREATE TABLE mx_workspace.user_recovery_codes (
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    code_digest TEXT NOT NULL UNIQUE,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(user_uid,code_digest)
);
CREATE TABLE mx_workspace.user_profile_photos (
    user_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    object_uid UUID NOT NULL UNIQUE REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    size BIGINT NOT NULL CHECK(size>0),
    updated_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.audit_log (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_uid TEXT NOT NULL UNIQUE,
    actor_uid TEXT NOT NULL,
    actor_name TEXT NOT NULL,
    actor_email TEXT NOT NULL,
    access_level BIGINT NOT NULL,
    action TEXT NOT NULL,
    method TEXT NOT NULL,
    path TEXT NOT NULL,
    target_type TEXT,
    target_uid TEXT,
    status_code BIGINT NOT NULL CHECK(status_code BETWEEN 100 AND 599),
    success BOOLEAN NOT NULL,
    user_agent TEXT,
    created_at BIGINT NOT NULL
);
CREATE INDEX origin_audit_actor ON mx_workspace.audit_log(actor_uid,created_at DESC);
CREATE INDEX origin_audit_action ON mx_workspace.audit_log(action,created_at DESC);
CREATE INDEX origin_audit_target ON mx_workspace.audit_log(target_type,target_uid,created_at DESC);
CREATE FUNCTION mx_workspace.audit_append_only() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'MX audit log is append-only' USING ERRCODE='23514';
END $$;
CREATE TRIGGER origin_audit_immutable BEFORE UPDATE OR DELETE ON mx_workspace.audit_log
FOR EACH ROW EXECUTE FUNCTION mx_workspace.audit_append_only();
