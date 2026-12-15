# Errors

[Back to the guide](README.md)

![The errors](images/errors.png)

Every error Laravel reports becomes an occurrence on the **Errors** page: a handler that returns a `500`, a panic, a job that fails, anything you pass to `laravel::report`. Occurrences of one type from one place in your code are one error, whatever their messages say, so a timeout that happens a thousand times is one row with a count of a thousand.

Each row shows the error's type and message, where it was reported, how often it happened in the window, how often over time, and when it was last seen. The list shows the open errors; switch to **Resolved** or **Ignored** to see the others. Search it by type, message, place or count, `type: *HttpError` or `message: timeout and count > 10` for example: see [Searching](search.md). A search that names a state, like `state: resolved`, looks in that state.

Responses your application returns on purpose, a `404` from `abort!` or a `422` from validation, are not errors. They are counted as client errors on their route.

## The page of one error

![One error](images/error.png)

- **What it says**: the message, the type, where it was reported, and when it was first and last seen, with the release that ran each time when you set `OBSERVE_RELEASE`.
- **The state**, with buttons to change it.
- **Occurrences** over the window.
- **Executions it happened in**: the requests, jobs and commands that hit it. Each opens as a [trace](traces.md), where you see what led up to the error.

## Open, resolved and ignored

Every error starts **open**. Mark it **resolved** once you have deployed a fix: if it is reported again, it opens again by itself, so a fix that didn't work doesn't go unnoticed. Mark an error **ignored** if you don't mean to fix it: it stays out of the open list however often it happens, and you can open it again at any time.
