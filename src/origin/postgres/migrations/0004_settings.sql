CREATE TABLE mx_workspace.deployment_config (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
    revision BIGINT NOT NULL DEFAULT 0 CHECK(revision>=0),
    config JSONB NOT NULL DEFAULT '{}' CHECK(jsonb_typeof(config)='object'),
    updated_at BIGINT NOT NULL DEFAULT 0
);
INSERT INTO mx_workspace.deployment_config(singleton) VALUES(TRUE);
CREATE TABLE mx_workspace.user_preferences (
    user_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK(revision>0),
    preferences JSONB NOT NULL CHECK(jsonb_typeof(preferences)='object'),
    updated_at BIGINT NOT NULL
);
