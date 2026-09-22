-- Durable adapter journal. Operations are replayed by stock-surface's kernel;
-- human_commands is a checked projection, never a second decision authority.
CREATE TABLE IF NOT EXISTS human_command_journal (
  sequence INTEGER PRIMARY KEY,
  command_id TEXT NOT NULL REFERENCES human_commands(command_id),
  operation_json TEXT NOT NULL,
  entry_json TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_human_journal_command ON human_command_journal(command_id, sequence);
CREATE TRIGGER IF NOT EXISTS human_journal_no_update BEFORE UPDATE ON human_command_journal
  BEGIN SELECT RAISE(ABORT, 'human_command_journal is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_journal_no_delete BEFORE DELETE ON human_command_journal
  BEGIN SELECT RAISE(ABORT, 'human_command_journal is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_command_no_delete BEFORE DELETE ON human_commands
  BEGIN SELECT RAISE(ABORT, 'human_commands is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_command_identity BEFORE UPDATE ON human_commands
  WHEN NEW.command_id IS NOT OLD.command_id OR NEW.kind IS NOT OLD.kind
    OR NEW.issued_by IS NOT OLD.issued_by OR NEW.payload_json IS NOT OLD.payload_json
    OR NEW.issued_at_ns IS NOT OLD.issued_at_ns
  BEGIN SELECT RAISE(ABORT, 'human_commands is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_decision_no_update BEFORE UPDATE ON human_decision_events
  BEGIN SELECT RAISE(ABORT, 'human_decision_events is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_decision_no_delete BEFORE DELETE ON human_decision_events
  BEGIN SELECT RAISE(ABORT, 'human_decision_events is immutable'); END;
