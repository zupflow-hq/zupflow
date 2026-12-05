-- Run limits: what an agent's runs may take, and what each run was admitted
-- with.
--
-- An agent holds up to four limits for its runs: turns, and tokens in three
-- counts (written, read outside the provider's prompt cache, read from it).
-- A run keeps the limits it was admitted with, its agent's then, tightened
-- by what it was started with, so a later change to the agent's never
-- changes a run under way. NULL sets no limit of its own: the run follows
-- the deployment's default for that count.
--
-- Runs admitted before this have none, and follow the deployment's.

ALTER TABLE agents ADD COLUMN max_turns INTEGER CHECK (max_turns IS NULL OR max_turns BETWEEN 1 AND 500);
ALTER TABLE agents ADD COLUMN max_output_tokens INTEGER CHECK (max_output_tokens IS NULL OR max_output_tokens >= 1);
ALTER TABLE agents ADD COLUMN max_uncached_input_tokens INTEGER
    CHECK (max_uncached_input_tokens IS NULL OR max_uncached_input_tokens >= 1);
ALTER TABLE agents ADD COLUMN max_cache_read_input_tokens INTEGER
    CHECK (max_cache_read_input_tokens IS NULL OR max_cache_read_input_tokens >= 1);

ALTER TABLE runs ADD COLUMN max_turns INTEGER CHECK (max_turns IS NULL OR max_turns BETWEEN 1 AND 500);
ALTER TABLE runs ADD COLUMN max_output_tokens INTEGER CHECK (max_output_tokens IS NULL OR max_output_tokens >= 1);
ALTER TABLE runs ADD COLUMN max_uncached_input_tokens INTEGER
    CHECK (max_uncached_input_tokens IS NULL OR max_uncached_input_tokens >= 1);
ALTER TABLE runs ADD COLUMN max_cache_read_input_tokens INTEGER
    CHECK (max_cache_read_input_tokens IS NULL OR max_cache_read_input_tokens >= 1);
