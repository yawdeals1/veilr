# Cutover runbook

## Retries

- Use exponential backoff with jitter, at most 5 attempts.
- Send an idempotency key with every charge so a retry is never taken twice.

## Rollback

Switch the feature flag off; accounts fall back to the legacy biller within a minute.
