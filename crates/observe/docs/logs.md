# Logs

[Back to the guide](README.md)

![The logs](images/logs.png)

The **Logs** page shows the lines your application wrote at or above its `LOG_LEVEL`, the newest first, with how many of each level over the window.

Filter by level to see only warnings and errors, or search the text. Every line written inside a request, a job or a command links to that execution, where the line is a tick on the waterfall among the statements and calls around it. Press **Load older lines** to read further back.

The fields of a line are kept with it, and shown under it. Don't log secrets: a line is stored as written.

To record no log lines at all, set `OBSERVE_LOGS=false`. Errors are still recorded.
