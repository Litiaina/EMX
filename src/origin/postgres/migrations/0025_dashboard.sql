CREATE TABLE mx_workspace.dashboard_config (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
    revision BIGINT NOT NULL DEFAULT 0 CHECK(revision>=0),
    config JSONB NOT NULL DEFAULT '{"widgets":[],"show_user_performance":false}'
        CHECK(jsonb_typeof(config)='object'),
    updated_at BIGINT NOT NULL DEFAULT 0
);
INSERT INTO mx_workspace.dashboard_config(singleton) VALUES(TRUE);
