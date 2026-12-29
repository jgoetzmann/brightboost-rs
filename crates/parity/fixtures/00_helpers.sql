-- Lives in this session only. Every time in the fixtures is an offset from now(), which is one
-- moment for all files. An event at `n.5` days never sits on the edge of a window of whole days.
CREATE FUNCTION pg_temp.ago(days numeric) RETURNS timestamp(3) LANGUAGE sql STABLE AS
$$ SELECT (date_trunc('milliseconds', now() AT TIME ZONE 'UTC') - days * interval '1 day')::timestamp(3) $$;
