# Traces

[Back to the guide](README.md)

![The traces](images/traces.png)

The **Traces** page searches the single executions that were kept: every request, job, command and task, unless you keep only a share of the ordinary ones with `OBSERVE_SAMPLE_RATE`. Failed and slow executions are always kept.

Narrow the search by kind, by failed or slow, by how long an execution took, by the user it ran for (see `laravel_observe::identify`), by text, or by trace. Sort by the latest or the slowest.

## One execution

Select an execution to open it as a waterfall: everything it did, on one clock.

![One execution](images/trace.png)

At the top, what it was and how it went: the route, job or command, its outcome, its duration, when it ran, for whom, in which release and on which instance, and how long it kept a thread.

Below, a row for every span: the statements, outgoing requests, cache operations, emails, views and your own spans, each at the moment it started and as long as it took. Indented rows ran inside the row above them. The log lines your application wrote are ticks on the same clock, and listed under the waterfall.

Select a row for its details. A statement shows its text, an outgoing request its address and status, a span of yours its fields and where in your code it was opened. Every span shows how long it kept a thread, and a span that held a thread up for `OBSERVE_BLOCKING_MS` or longer is marked **Blocked**: here, the PDF rendered on the request's thread.

## A request and the jobs it dispatched

A job runs later, often in another process. It still joins the trace of the request, command or scheduled task that dispatched it.

![A job on the trace of the request that dispatched it](images/trace-job.png)

The job's page names what started it and lists the other executions on its trace, with links both ways. A job that dispatches another job passes the trace on.

## When something failed

![A failed request](images/trace-failed.png)

A failed execution shows its error at the top, with a link to the [error](errors.md) and every other execution it happened in, and the waterfall shows what ran up to that moment.
