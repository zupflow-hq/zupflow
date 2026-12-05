/**
 * Run limits: what an agent's runs may take, and what one run was started
 * with. A run keeps the limits it was created with, as it keeps its model:
 * its agent's then, tightened by its own, with the deployment's defaults for
 * the rest. The mock's deployment allows ten turns and limits no tokens.
 */
import { MAX_TOKENS_LIMIT, MAX_TURNS_LIMIT, type RunError, type RunLimits } from "@zupflow/sdk";
import { z } from "zod";
import type { AgentRow, RunRow } from "./model";

/** A run asked for more of `field` than `most`, the most its agent's runs may take. */
export class LimitAboveAgent extends Error {
  constructor(
    readonly field: keyof RunLimits,
    readonly most: number,
  ) {
    super(`${field} above the agent's`);
  }
}

/** What this deployment allows a run whose agent sets nothing. */
export const DEPLOYMENT_LIMITS: RunLimits = {
  max_turns: 10,
  max_output_tokens: null,
  max_uncached_input_tokens: null,
  max_cache_read_input_tokens: null,
  on_limit: null,
};

const FIELDS = ["max_turns", "max_output_tokens", "max_uncached_input_tokens", "max_cache_read_input_tokens"] as const;

const turns = z
  .number(`Use a whole number from 1 to ${MAX_TURNS_LIMIT}.`)
  .int(`Use a whole number from 1 to ${MAX_TURNS_LIMIT}.`)
  .min(1, `Use a whole number from 1 to ${MAX_TURNS_LIMIT}.`)
  .max(MAX_TURNS_LIMIT, `Use a whole number from 1 to ${MAX_TURNS_LIMIT}.`)
  .nullable()
  .optional();
const tokens = z
  .number("Use a whole number of tokens, 1 or more.")
  .int("Use a whole number of tokens, 1 or more.")
  .min(1, "Use a whole number of tokens, 1 or more.")
  .max(MAX_TOKENS_LIMIT, "Use a smaller number of tokens.")
  .nullable()
  .optional();

/** `limits` as a body sends it: an object of the four counts and what to do at one, each optional. */
export const limitsInput = z.object(
  {
    max_turns: turns,
    max_output_tokens: tokens,
    max_uncached_input_tokens: tokens,
    max_cache_read_input_tokens: tokens,
    on_limit: z.enum(["fail", "wrap_up"], "Use `fail` or `wrap_up`.").nullable().optional(),
  },
  "Send the limits as an object.",
);
type LimitsInput = z.infer<typeof limitsInput>;

/** An agent's limits as sent: the whole set, a count left out being none; `null` when none is set. */
export function agentLimits(input: LimitsInput | null): RunLimits | null {
  if (input === null) return null;
  const limits: RunLimits = {
    max_turns: input.max_turns ?? null,
    max_output_tokens: input.max_output_tokens ?? null,
    max_uncached_input_tokens: input.max_uncached_input_tokens ?? null,
    max_cache_read_input_tokens: input.max_cache_read_input_tokens ?? null,
    on_limit: input.on_limit ?? null,
  };
  return FIELDS.some((field) => limits[field] !== null) || limits.on_limit !== null ? limits : null;
}

/**
 * The limits a run of `agent` starts with: the agent's, and the deployment's
 * default for each count it leaves out, tightened by what the run sends. A
 * count the run sets above its agent's is refused (`LimitAboveAgent`): a run
 * is held tighter than its agent, never looser.
 */
export function runLimits(agent: Pick<AgentRow, "limits">, input: LimitsInput = {}): RunLimits {
  const limits = { ...DEPLOYMENT_LIMITS };
  for (const field of FIELDS) {
    const own = agent.limits?.[field] ?? null;
    if (own !== null) limits[field] = own;
    const asked = input[field] ?? null;
    if (asked === null) continue;
    const most = limits[field];
    if (most !== null && asked > most) throw new LimitAboveAgent(field, most);
    limits[field] = asked;
  }
  // What to do at a limit is neither tighter nor looser: the run's own word stands.
  limits.on_limit = input.on_limit ?? agent.limits?.on_limit ?? null;
  return limits;
}

/**
 * The limit a run has reached before its next request to the model, if any:
 * its turns, then each token count against what its answers took so far.
 */
export function limitReached(run: Pick<RunRow, "limits" | "usage" | "attempts">): RunError | null {
  const { limits, usage } = run;
  const turnsTaken = run.attempts.filter((attempt) => attempt.committed).length;
  if (limits.max_turns !== null && turnsTaken >= limits.max_turns) {
    return {
      code: "too_many_turns",
      message: `The agent took ${limits.max_turns} turns without finishing. Start a run with a narrower request.`,
    };
  }
  const raise = "Raise the agent's limit, or start a run with a narrower request.";
  const counts: [number | null, number, (used: number, limit: number) => string][] = [
    [
      limits.max_output_tokens,
      usage.output_tokens,
      (used, limit) => `The run's model wrote ${used} tokens, reaching its limit of ${limit}. ${raise}`,
    ],
    [
      limits.max_uncached_input_tokens,
      usage.input_tokens - usage.cache_read_input_tokens,
      (used, limit) =>
        `The run's model read ${used} tokens outside its provider's prompt cache, reaching its limit of ${limit}. ${raise}`,
    ],
    [
      limits.max_cache_read_input_tokens,
      usage.cache_read_input_tokens,
      (used, limit) =>
        `The run's model read ${used} tokens from its provider's prompt cache, reaching its limit of ${limit}. ${raise}`,
    ],
  ];
  for (const [limit, used, message] of counts) {
    if (limit !== null && used >= limit) return { code: "token_limit", message: message(used, limit) };
  }
  return null;
}
