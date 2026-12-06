# Changelog

All notable changes to `laravel-apn` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `Apn` notification channel, which sends to the Apple Push Notification service over HTTP/2 with a key (`.p8`) and one request per device.
- The `ApnVoip` channel, for incoming calls through PushKit.
- `ApnMessage`, with alerts, badges, sounds, localized text, background and Live Activity notifications, delivery options, every push type and any other key of the payload.
- `send`, for a push without a notification, and `Report`, which says what happened on each device.
- The `DeliveryFailed` event, dispatched for each device APNs refused, so tokens that no longer work can be deleted.
- `ApnServiceProvider`, which reads `APN_KEY_ID`, `APN_TEAM_ID`, `APN_BUNDLE_ID`, `APN_PRIVATE_KEY`, `APN_PRODUCTION`, `APN_TIMEOUT` and `APN_URL`, and checks the key when the application starts.
