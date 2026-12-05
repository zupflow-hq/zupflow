-- What a run does at a limit, and the turn it wrapped up with.
--
-- An agent's limits, and a run's, may say what a run does when it reaches
-- one: `fail` (as before, and what NULL means) or `wrap_up`, which asks the
-- model once more for a last answer without tools. A run that did keeps the
-- turn it asked with: that turn's requests carry the note, and the run asks
-- for no turn after it. A run that completed with one ended at a limit.

ALTER TABLE agents ADD COLUMN on_limit TEXT CHECK (on_limit IS NULL OR on_limit IN ('fail', 'wrap_up'));
ALTER TABLE runs ADD COLUMN on_limit TEXT CHECK (on_limit IS NULL OR on_limit IN ('fail', 'wrap_up'));
ALTER TABLE runs ADD COLUMN wrap_up_turn INTEGER CHECK (wrap_up_turn IS NULL OR wrap_up_turn >= 0);
