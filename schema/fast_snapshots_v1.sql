-- Opt in after upgrading all readers. Older builds require the original catalog.
CREATE INDEX IF NOT EXISTS ix_units_rejected_v1 ON units(outcome) WHERE outcome='rejected';
