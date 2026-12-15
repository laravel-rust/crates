# Requests, jobs, commands and scheduled tasks

[Back to the guide](README.md)

These are the pages for the work your application does: a request it answers, a job a worker runs, a console command, a scheduled task. Ticks, background tasks and workflows get pages of the same kind once your application runs one.

## The lists

![The requests](images/requests.png)

**Requests** lists every route with its calls, failures, median, 95th percentile and total time in the window. A route is a route, not a path: `/products/{slug}` is one row however many products there are. Requests that matched no route are grouped as `(no route)` by method.

The list starts sorted by total time, because the routes that take the most time in all are usually the ones worth making faster. Select a column's heading to sort by it, and again to turn the order round. Search the list by name or by its figures in the window, `name: /checkout/* and p95 > 200ms` for example: [Searching](search.md) has the language and the fields. The charts above the list then show the operations that match. The order and the search are kept in the address.

Failures are server errors, `500` and up. Client errors such as `404` and `422` are counted apart: they are your application answering as it should.

![The jobs](images/jobs.png)

**Jobs** lists every job class by the same figures. A job that failed and was tried again counts each attempt.

![The commands](images/commands.png)

**Commands** lists the console commands that ran. `migrate`, `db:*`, `make:*` and Observe's own commands are left out; add more with `OBSERVE_IGNORE_COMMANDS`.

![The scheduled tasks](images/schedule.png)

**Scheduled tasks** lists each task by its name, so give your tasks names with `.name("...")`.

## The page of one route

Select a row to open its page. The page of a job, a command or a task has the same parts.

![The page of one route](images/request.png)

- **The figures** of the window, each compared with the window before: calls, the share that failed, median, 95th percentile, the slowest run and the total time.
- **Calls** over the window, split into those that went well, client errors and failures, and **response time** as the median and the 95th percentile.
- **How durations are spread**: how many calls took how long. A route with two humps in this chart does two different things, a cache hit and a miss for example. Use the table button for the exact counts.
- **Where its time goes**: its time split between statements, outgoing requests, cache, mail, your spans and its own code.
- **What it runs**: the statements, calls and functions inside it, by the time they took. A statement that runs several times in one call shows how many times, which is where an N+1 shows up.
- **On a thread**: how much of a call is its own code, how long it keeps a thread, and how often its own code kept a thread too long. See [Slow functions](slow-functions.md).
- **Single executions**: the latest, the slowest and the failed calls that were kept. Each opens as a [trace](traces.md), and **Search them in Traces** opens them all on the Traces page, to search them further.
