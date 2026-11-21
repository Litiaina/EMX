-- Keep expiry and cancelled-intent recovery ordered and scoped to their
-- lifecycle instead of walking the complete personal Drive catalogue.
CREATE INDEX origin_drive_expiry ON mx_workspace.drive_uploads(attempted_at,native_operation)
 WHERE NOT completed AND NOT cancelled;
CREATE INDEX origin_drive_cancelled ON mx_workspace.drive_uploads(native_operation,attempted_at)
 WHERE cancelled AND NOT completed;
