-- Safe bounded query with projection and limit
SELECT id, event_type, created_at FROM large_audit_logs ORDER BY id DESC LIMIT 50;
