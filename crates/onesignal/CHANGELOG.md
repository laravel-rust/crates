# Changelog

All notable changes to `laravel-onesignal-channel` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `OneSignal` notification channel, which posts to OneSignal's current push API with an App API key.
- `OneSignalMessage`, with a title, text, translations, a link, an icon, an image, buttons, data, templates and any other field of the API.
- `Target`, for reaching users by external ID or alias, devices by subscription ID, segments, and tags or other filters.
- `send`, for a push without a notification, and `Receipt`, which tells a request OneSignal accepted from a notification it could deliver.
- `OneSignalServiceProvider`, which reads `ONESIGNAL_APP_ID`, `ONESIGNAL_REST_API_KEY`, `ONESIGNAL_REST_API_URL` and `ONESIGNAL_TIMEOUT`.
