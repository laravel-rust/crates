# Where the time goes

[Back to the guide](README.md)

These pages list what your executions do inside them: database statements, outgoing requests, cache operations, mail, views and the spans you open yourself. Each section appears once your application uses it.

## Queries

![The queries](images/queries.png)

**Queries** lists every statement your application ran, grouped by its text with the values taken out: `select * from orders where id = ?` is one row whatever the id. The figures are the ones of the other lists, and the total time tells you which statements your database spends its time on.

Search these lists like the others: `statement: orders and calls > 100` finds the busy statements that touch a table, `name: *stripe* and failed > 0` the calls to one host that failed. [Searching](search.md) has the rest.

## The page of one statement

![The page of one statement](images/statement.png)

A statement's page shows its text, with a button to copy it, and two things the other pages don't have:

- **Indexes and how it is run.** Whether an index serves the statement, and if none does, the index that would, as SQL and as a line for a migration. If the statement runs several times in one execution, it says so here, with how many times. [Slow queries](slow-queries.md) explains how the advice is made and how far to trust it.
- **Where it runs**: the routes, jobs and commands that ran it, by the time it took in each, and how many times per run.

## Outgoing requests

![The outgoing requests](images/outgoing.png)

**Outgoing requests** lists the calls your application made with Laravel's HTTP client, grouped by method and host. Values in their query strings are replaced before they are stored.

## Cache and Redis

![The cache](images/cache.png)

**Cache** lists cache operations by kind: gets, puts, removals. A get that is much slower than the others usually means the store is far away or overloaded. **Redis** lists the commands sent to Redis.

## Mail and Views

![The mail](images/mail.png)

**Mail** shows emails rendered and sent. Addresses, subjects and bodies are not recorded. **Views** lists the templates your application rendered.

## Your spans

![Your spans](images/spans.png)

**Your spans** lists the spans you open in your own code with `#[tracing::instrument]`, a span macro, or `laravel_observe::measure`. They are told apart by module and name, and each shows where in your code it is opened. A span's page shows the same figures as a route's, how long it keeps a thread, and **where it runs**: the routes and jobs that call it.

To find which of your functions are slow, or hold a thread up, use [Slow functions](slow-functions.md).
