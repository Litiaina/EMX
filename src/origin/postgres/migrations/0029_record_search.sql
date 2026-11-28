CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE INDEX origin_record_values_search ON mx_workspace.record_values
    USING gin ((value #>> '{}') gin_trgm_ops)
    WHERE jsonb_typeof(value) <> 'array';

CREATE INDEX origin_record_files_search ON mx_workspace.record_files
    USING gin (file_name gin_trgm_ops) WHERE deleted_at IS NULL;
