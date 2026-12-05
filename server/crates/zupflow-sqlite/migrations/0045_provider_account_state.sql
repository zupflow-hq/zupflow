-- A model connection whose provider answered that the account behind its
-- key has nothing left to spend.
--
-- The key itself is fine, so this is kept beside `status` (`active` or
-- `invalid_key`), not in it: runs are still tried, each failing
-- `model_out_of_credits` until the account is topped up with the provider,
-- and the first answer clears it. What Zupflow observed, not a person's
-- change, like a refused key: `updated_at` stays and nothing is audited.

ALTER TABLE model_connections ADD COLUMN out_of_credits_at INTEGER;
