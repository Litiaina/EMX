ALTER TABLE mx_origin.purge_jobs
    ADD COLUMN attempts BIGINT NOT NULL DEFAULT 0 CHECK(attempts>=0),
    ADD COLUMN next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp();
CREATE INDEX origin_purge_ready ON mx_origin.purge_jobs(next_attempt_at,object_uid);
