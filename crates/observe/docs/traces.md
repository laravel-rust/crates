# Traces

[Back to the guide](README.md)

![The traces](images/traces.png)

The **Traces** page lists the single executions that were kept: every request, job, command and task, unless you keep only a share of the ordinary ones with `OBSERVE_SAMPLE_RATE`. Failed and slow executions are always kept.

Search them by anything they have: `status >= 500`, `kind: job and failed: true`, `user: taylor@example.com and duration > 1s`, `path: /checkout/*`, or a word of their error. [Searching](search.md) has the whole language and every field. Point at a kind, a name, an outcome or a user in the list and press **+** to add it to the search. Sort by the latest or the slowest, and press **Show more** for the rows after the first fifty.

Paste a trace identifier from a log line or a bug report as `trace: 4bf92f3577b34da6a3ce929d0e0e4736`. A trace or an execution that you name in full is found whenever it ran, not only in the window you are looking at.

## One execution

Select an execution to open it.

![One execution](images/trace.png)

At the top, what it was and how it went: the route, job or command, its outcome, its duration, when it ran, for whom, in which release, on which instance and in which pod, and how long it kept a thread. The user, the instance, the pod with its namespace and cluster, the release and the trace are links: each opens the Traces page searched for the executions that share it.

Below, everything it did, in one of three views. The tabs at the top of the panel change the view, the arrow keys move between them, and the address remembers the one you chose. A span you selected stays selected when you change the view.

### The waterfall

A row for every span: the statements, outgoing requests, cache operations, emails, views and your own spans, each at the moment it started and as long as it took. Indented rows ran inside the row above them. The log lines your application wrote are ticks on the same clock, and listed under the waterfall.

Select a row for its details. A statement shows its text, an outgoing request its address and status, a span of yours its fields and where in your code it was opened. Every span shows how long it kept a thread, and a span that held a thread up for `OBSERVE_BLOCKING_MS` or longer is marked **Blocked**: here, the PDF rendered on the request's thread.

### The graph

![One execution as a graph](images/trace-graph.png)

The graph shows what called what, from left to right: the execution, what it called, and what those called in turn. Calls of the same thing from the same place are one box that says how often it ran: here `price_order` ran one statement four times, and the graph shows it as `4× SELECT products`. A statement that runs once for every row of a long list is still one box. The line to a box is wider the larger the box's share of the execution's time.

Select a box for its details: for one span, what the waterfall shows; for a box of several, how long they took together, on average and at most.

What dispatched this execution and what it dispatched stand beside it as dashed boxes. Each opens its own page.

### The sequence

![One execution as a sequence](images/trace-sequence.png)

The sequence shows who the application talked to, in the order it did. There is a lifeline for whoever started the execution, one for the application, and one for each database, host, cache or mail server it called. A call is an arrow to its lifeline, with its name above the arrow and the time it took below. The application's own functions loop back to its own line. Calls of the same thing one after another are one step that says how often it ran, and a call that failed is red and says so.

Select a step for its details. The names of the lifelines stay in sight while a long sequence scrolls.

### Finding spans

![A search among the spans of one execution](images/trace-find.png)

The bar above the views searches the spans of this execution: `kind: query and duration > 10ms`, `statement: orders`, `failed: true or blocked: true`, `cache.hit: false`. What matches is highlighted in all three views and the rest turns grey. The sentence beside the legend says how many spans match.

The search stays when you change the view, and the address carries it, so a link opens the same execution with the same spans marked. [Searching](search.md#the-spans-of-one-execution) lists what a span is searched by.

## A request and the jobs it dispatched

A job runs later, often in another process. It still joins the trace of the request, command or scheduled task that dispatched it.

![A job on the trace of the request that dispatched it](images/trace-job.png)

The job's page names what started it. Under the views, **On the same trace** draws the whole trace, from the request to the last job, and lists its executions, with links both ways. A job that dispatches another job passes the trace on. To list a whole trace, search the Traces page for `trace:` and its identifier. To list what one execution dispatched, search for `parent:` and that execution's identifier.

## A request that asks another service

A request made with Laravel's HTTP client takes its trace along, and a service that records with Observe too continues it. The drawing under the views then has a lifeline for each service, and the waterfall, the graph and the sequence name the service that answered each request. [One trace across services](services.md#one-trace-across-services) shows it.

## When something failed

![A failed request](images/trace-failed.png)

A failed execution shows its error at the top, with a link to the [error](errors.md) and every other execution it happened in, and the views show what ran up to that moment.
