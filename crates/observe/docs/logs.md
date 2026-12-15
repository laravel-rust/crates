# Logs

[Back to the guide](README.md)

![The logs](images/logs.png)

The **Logs** page shows the lines your application wrote at or above its `LOG_LEVEL`, the newest first, with how many of each level over the window.

Search the lines like any other list: `level >= warn`, `message: "payment declined"`, `target: app::jobs`. The fields of a line are searched by their own names, with `fields.` before them: `fields.order: 349`, or `fields.order: *` for every line that has the field. The chart then counts the lines that match. [Searching](search.md) has the whole language.

![A search of the log lines](images/logs-search.png)

Point at a level, a target or a field of a line, and two small buttons come up beside it: **+** narrows the list to the lines that have that value, **−** leaves them out. The select beside the bar is a shortcut for the level.

Every line written inside a request, a job or a command links to that execution, where the line is a tick on the waterfall among the statements and calls around it. Press **Load older lines** to read further back. **Export** saves the lines on the page as a CSV file.

The fields of a line are kept with it, and shown under it. Don't log secrets: a line is stored as written.

To record no log lines at all, set `OBSERVE_LOGS=false`. Errors are still recorded.
