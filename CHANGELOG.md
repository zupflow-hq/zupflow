# Changelog

## Unreleased

- **A run's usage counts every answer its provider returned.** `usage` was the sum of a run's committed turns; it now also counts an answer that came back after the run was cancelled or failed, or after another worker took it over. `usage` gains `model_attempts` and `attempts_without_usage`: the requests sent to the model, and how many of them ended with no answer to count.
- `run.failed` and `run.cancelled` events carry the run's `usage`, as `run.completed` does.
- A `model.answered` timeline event for each answer, with what the provider counted for it and whether it became a turn.
- `GET /v1/workspaces/{ws}/runs/{run}/attempts` (`runs.attempts` in the SDK) lists the requests a run sent its model, each with its own usage.
- **Failure codes say who failed.** `model_failed` is split: `model_out_of_credits` when the provider's account behind a connection's key has nothing left to spend, and `model_refused` when the provider refuses a request with a key it accepts; `model_failed` stays for the rest. A connection whose account is empty reads `out_of_credits` until the provider answers again. The contract lists every code a run fails with (`RunErrorCode`).
- **A custom chat's message is traced to its run.** The answer to a `message.created` event carries `message_id`; a channel run lists the messages it took in, each `started`, `steered` or `collected` (`channel.messages`); and `GET /v1/workspaces/{ws}/runs?channel_message_id=` finds the run that took a message in.
- **Run limits for each agent.** An agent's `limits` bound what each of its runs may take: `max_turns`, and tokens in three counts (`max_output_tokens`, `max_uncached_input_tokens`, `max_cache_read_input_tokens`). A run can be started tighter than its agent, never looser, and keeps the limits it started with; its `limits` show them. A run that reaches a token limit fails `token_limit`. `ZUPFLOW_MAX_TURNS` stays the default for agents that set no turn limit, and `ZUPFLOW_MAX_RUN_OUTPUT_TOKENS`, `ZUPFLOW_MAX_RUN_UNCACHED_INPUT_TOKENS` and `ZUPFLOW_MAX_RUN_CACHE_READ_INPUT_TOKENS` set the token defaults.
- **A run can end with an answer at a limit.** `limits.on_limit: "wrap_up"` has a run that reaches a limit ask its model once more, without tools, for what it did and what is left; the run completes with that answer and `ended_by: "limit"`. `fail`, the default, fails it as before.

## 0.1.0 (alpha) — 2026-10-24

The first public release.

- The API server: organizations, isolated workspaces per customer, apps through MCP, hosted Connect, agents with granted tools, a tool policy with approvals, durable runs, signed webhooks and an audit log, with Sandbox and Production kept apart.
- The Console, for your team to configure and watch all of it.
- `@zupflow/sdk` and `@zupflow/contract` on npm.
- Documentation at [docs.zupflow.com](https://docs.zupflow.com).
