# Changelog

## Unreleased

- **A run's usage counts every answer its provider returned.** `usage` was the sum of a run's committed turns; it now also counts an answer that came back after the run was cancelled or failed, or after another worker took it over. `usage` gains `model_attempts` and `attempts_without_usage`: the requests sent to the model, and how many of them ended with no answer to count.
- `run.failed` and `run.cancelled` events carry the run's `usage`, as `run.completed` does.
- A `model.answered` timeline event for each answer, with what the provider counted for it and whether it became a turn.
- `GET /v1/workspaces/{ws}/runs/{run}/attempts` (`runs.attempts` in the SDK) lists the requests a run sent its model, each with its own usage.

## 0.1.0 (alpha) — 2026-10-24

The first public release.

- The API server: organizations, isolated workspaces per customer, apps through MCP, hosted Connect, agents with granted tools, a tool policy with approvals, durable runs, signed webhooks and an audit log, with Sandbox and Production kept apart.
- The Console, for your team to configure and watch all of it.
- `@zupflow/sdk` and `@zupflow/contract` on npm.
- Documentation at [docs.zupflow.com](https://docs.zupflow.com).
