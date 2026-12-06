# Changelog

All notable changes to `laravel-microsoft-teams` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `Teams` notification channel, with `Webhook` routes: the default webhook, named webhooks, and literal URLs.
- `TeamsMessage`, a builder for Adaptive Cards: titles, text, facts, images, buttons, mentions, tones, and raw elements and actions.
- `send`, for posting a message without a notification.
- `TeamsServiceProvider`, which reads `TEAMS_WEBHOOK_URL` and `TEAMS_TIMEOUT` and checks configured webhooks at boot.
