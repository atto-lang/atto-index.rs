-- Function-granular refresh deletes rows by both unit and function owner.
-- Additive: existing stores retain their prior indexes and data.
CREATE INDEX IF NOT EXISTS ix_refs_unit_fn ON refs(unit_id,fn);
CREATE INDEX IF NOT EXISTS ix_field_refs_unit_fn ON field_refs(unit_id,fn);
CREATE INDEX IF NOT EXISTS ix_flows_unit_fn ON flows(unit_id,fn);
CREATE INDEX IF NOT EXISTS ix_sites_unit_fn ON sites(unit_id,fn);
CREATE INDEX IF NOT EXISTS ix_site_keys_unit_fn ON site_keys(unit_id,fn);
